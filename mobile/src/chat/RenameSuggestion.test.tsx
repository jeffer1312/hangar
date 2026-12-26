// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({
  server: { id: 'srv', label: 'Casa', baseUrl: 'https://srv.test', token: 't' },
  row: { serverId: 'srv', name: 'sessao', cwd: '/home/u/x', rename_suggestion: 'tela-login' as string | null,
    description: null as string | null, description_suggestion: 'tela de login do app' as string | null },
  router: { replace: vi.fn() },
  rename: vi.fn(), describe: vi.fn(), toast: { ok: vi.fn(), erro: vi.fn() }, renameInOrder: vi.fn(),
}));
vi.mock('expo-router', () => ({ useRouter: () => h.router }));
vi.mock('react-native-keyboard-controller', () => ({ useKeyboardState: (pick: (s: { isVisible: boolean }) => unknown) => pick({ isVisible: false }) }));
vi.mock('../stores/servers', () => ({ useServers: (pick: (s: { servers: unknown[] }) => unknown) => pick({ servers: [h.server] }) }));
vi.mock('../stores/sessions', () => {
  const state = () => ({ rows: [h.row] });
  return { useSessions: Object.assign((pick: (s: ReturnType<typeof state>) => unknown) => pick(state()), { getState: state }) };
});
vi.mock('../ui/Toast', () => ({ toast: h.toast }));
vi.mock('../stores/aparencia', () => ({ useAparencia: { getState: () => ({ renameInOrder: h.renameInOrder }) } }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  requestRenameSuggestionOnce: () => null,
  renameSession: h.rename,
  setSessionDescription: h.describe,
}));

const { RenameSuggestion } = await import('./RenameSuggestion');
const { readDraft, writeDraft } = await import('../stores/drafts');

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  vi.clearAllMocks();
  h.row.description = null;
  h.row.description_suggestion = 'tela de login do app';
  h.rename.mockResolvedValue({ ok: true, name: 'tela-login' });
  h.describe.mockResolvedValue('tela de login do app');
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const render = () => act(() => root.render(createElement(RenameSuggestion, { serverId: 'srv', name: 'sessao', userMessages: 1 })));
const applyButton = () => [...host.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent === m.rename_suggest_apply())!;

it('mostra a descrição sugerida e, ao renomear, grava a descrição no nome novo', async () => {
  render();
  expect(host.textContent).toContain(`${m.rename_suggest_description()} tela de login do app`);
  await act(async () => applyButton().click());
  expect(h.rename).toHaveBeenCalledWith('sessao', 'tela-login', h.server);
  expect(h.describe).toHaveBeenCalledExactlyOnceWith(h.server, 'tela-login', 'tela de login do app');
  expect(h.toast.ok).toHaveBeenCalledWith('tela-login');
  expect(h.router.replace).toHaveBeenCalledWith('/s/srv/tela-login');
  expect(h.renameInOrder).toHaveBeenCalledWith('srv::sessao', 'srv::tela-login');
});

it('o rascunho, com o áudio que ele leva, vai para o nome novo', async () => {
  const voice = { uri: 'file:///voice.wav', name: 'ditado.wav', mime: 'audio/wav', kind: 'file' as const, voiceId: '1-a' };
  writeDraft('srv', 'sessao', { version: 1, text: '', revision: 1, transcript: null, attachments: [voice], submission: null });
  render();
  await act(async () => applyButton().click());
  expect(readDraft('srv', 'tela-login')?.attachments).toEqual([voice]);
  expect(readDraft('srv', 'sessao')).toBeNull();
});

it('sessão que já tem descrição não mostra nem grava a sugerida', async () => {
  h.row.description = 'escrita por mim';
  render();
  expect(host.textContent).not.toContain(m.rename_suggest_description());
  await act(async () => applyButton().click());
  expect(h.rename).toHaveBeenCalledOnce();
  expect(h.describe).not.toHaveBeenCalled();
});

it('falha ao gravar a descrição aparece, e o nome novo continua valendo', async () => {
  h.describe.mockRejectedValue(new Error('longa demais'));
  render();
  await act(async () => applyButton().click());
  expect(h.toast.erro).toHaveBeenCalledWith(m.session_description_save_failed({ error: 'longa demais' }));
  expect(h.toast.ok).toHaveBeenCalledWith('tela-login');
});
