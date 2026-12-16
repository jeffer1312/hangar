// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import OAuthCallbackRoute from '../../../app/slack/callback';

const mocks = vi.hoisted(() => ({
  params: {} as Record<string, string>,
  router: { canGoBack: () => true, back: vi.fn(), replace: vi.fn(), push: vi.fn() },
  finish: vi.fn(),
  ok: vi.fn(),
  erro: vi.fn(),
}));

vi.mock('expo-router', () => ({ useLocalSearchParams: () => mocks.params, useRouter: () => mocks.router }));
vi.mock('../../stores/oauthPending', () => ({ finishPendingOAuth: mocks.finish }));
vi.mock('../../stores/servers', () => {
  const state = { ready: true, servers: [] };
  return { useServers: Object.assign((pick: (s: typeof state) => unknown) => pick(state), { getState: () => state }) };
});
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../config/InfoNotice', () => ({ InfoNotice: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: mocks.ok, erro: mocks.erro } }));

let root: Root;
let host: HTMLElement;
const render = () => act(() => { root.render(createElement(OAuthCallbackRoute)); });
const settle = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  host = document.createElement('div');
  root = createRoot(host);
  mocks.params = { state: 's1', code: 'c1' };
  vi.clearAllMocks();
});
afterEach(() => { act(() => root.unmount()); });

it('saiu da tela durante a espera: o aviso aparece, mas não fecha a tela de baixo', async () => {
  let resolve!: (value: { kind: 'done' }) => void;
  mocks.finish.mockReturnValueOnce(new Promise((r) => { resolve = r; }));
  render();
  act(() => root.unmount());
  root = createRoot(host);
  resolve({ kind: 'done' });
  await settle();
  expect(mocks.ok).toHaveBeenCalledTimes(1);
  expect(mocks.router.back).not.toHaveBeenCalled();
});

it('com a tela montada volta para Integrações', async () => {
  mocks.finish.mockResolvedValueOnce({ kind: 'done' });
  render();
  await settle();
  expect(mocks.router.back).toHaveBeenCalledTimes(1);
});

it('retorno com state novo é tratado; o mesmo state de novo, não', async () => {
  mocks.finish.mockResolvedValue({ kind: 'done' });
  render();
  await settle();
  mocks.params = { state: 's2', code: 'c2' };
  render();
  await settle();
  mocks.params = { state: 's2', code: 'c3' };
  render();
  await settle();
  expect(mocks.finish.mock.calls.map(([request]) => request.state)).toEqual(['s1', 's2']);
});
