// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const state = vi.hoisted(() => ({
  servers: [{ id: 'casa', label: 'Casa', baseUrl: 'http://x', token: 't' }],
  rows: [
    { serverId: 'casa', name: 'sem-terminal', state: 'idle', last_activity: 9, headless: true },
    { serverId: 'casa', name: 'com-terminal', state: 'idle', last_activity: 8, headless: false },
  ],
  appStateListener: undefined as ((s: string) => void) | undefined,
  loadArchive: vi.fn(async () => []),
}));
vi.mock('../../stores/prefs', () => ({ prefs: { getBoolean: () => undefined, set: () => {} } }));
vi.mock('../pair/identities', () => ({ useIdentities: () => ({ identities: new Map() }) }));
vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  // O mock comum não exporta o RefreshControl; com vi.mock por cima o vitest exige cada nome usado.
  return { ...native, RefreshControl: () => null,
    AppState: {
      currentState: 'active',
      addEventListener: (_event: string, fn: (s: string) => void) => {
        state.appStateListener = fn;
        return { remove: () => { if (state.appStateListener === fn) state.appStateListener = undefined; } };
      },
    },
    View: ({ testID, ...props }: import('react-native').ViewProps) => createElement(native.View, { ...props, ...{ 'data-testid': testID } }) };
});
vi.mock('../../ui/ProviderGlyph', () => ({ ProviderGlyph: ({ provider }: { provider: string }) => createElement('i', { 'data-provider': provider }) }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock('../../stores/sessions', () => ({
  useSessions: Object.assign((pick: (s: unknown) => unknown) => pick({ rows: state.rows, byServer: [] }), {
    getState: () => ({ byServer: [] }),
  }),
}));
vi.mock('../../stores/servers', () => ({
  useServers: Object.assign((pick: (s: unknown) => unknown) => pick(state), { getState: () => state }),
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getArchiveRecentForServer: state.loadArchive,
}));

import { ConversationList } from './ConversationList';
import { useRowOptions } from '../../stores/rowOptions';
import { groupColor, groupGlobal, ROW_OPTIONS, TAG_COLOR_HEX, type AggSession } from '@hangar/core';
import { groupLooks } from './sessionSections';

it('conversas vivas mostram o sinal e anunciam sessão sem terminal', async () => {
  const host = document.createElement('div');
  const root = createRoot(host);
  try {
    await act(async () => root.render(createElement(ConversationList, { header: createElement('div'), onClose: () => {} })));
    const headless = host.querySelector('button[aria-label^="sem-terminal,"]');
    const signal = headless?.querySelector(`[role="image"][aria-label="${m.criar_modo_exec_headless()}"]`);
    expect(signal).not.toBeNull();
    expect(headless?.getAttribute('aria-label')).toContain(m.criar_modo_exec_headless());
    expect(signal?.previousElementSibling?.textContent).toBe('sem-terminal');
    const title = signal?.previousElementSibling as HTMLElement;
    expect(title.style.flexGrow).not.toBe('1');
    expect(title.style.flexShrink).toBe('1');
    expect(host.querySelector('button[aria-label^="com-terminal,"] [role="image"]')).toBeNull();
  } finally { act(() => root.unmount()); }
});

it('modo Conversas: a etiqueta do grupo aparece sempre e a cor só com Cor por grupo', async () => {
  const previous = state.rows;
  state.rows = [
    { serverId: 'casa', name: 'ABC-1-front', state: 'idle', last_activity: 9, pair_gid: 'g1', pair_peers: ['ABC-1-back'], pair_tag: { label: 'bulas', color: null } },
    { serverId: 'casa', name: 'ABC-1-back', state: 'idle', last_activity: 8, pair_gid: 'g1', pair_peers: ['ABC-1-front'] },
    { serverId: 'casa', name: 'solta', state: 'idle', last_activity: 7 },
  ] as never;
  const host = document.createElement('div');
  const root = createRoot(host);
  const live = state.rows as unknown as AggSession[];
  const looks = groupLooks(live, groupGlobal(live, new Map()), new Map());
  const render = () => act(async () => root.render(createElement(ConversationList, { header: createElement('div'), onClose: () => {}, looks })));
  try {
    await render();
    expect(host.querySelector('button[aria-label^="ABC-1-back,"]')?.textContent).toContain('bulas');
    expect(host.querySelector('button[aria-label^="solta,"]')?.textContent).not.toContain('bulas');
    expect(host.querySelector('[data-testid="group-stripe"]')).toBeNull();
    useRowOptions.setState({ options: Object.fromEntries(ROW_OPTIONS.map((o) => [o, o === 'group_colors'])) as never });
    await render();
    const stripes = [...host.querySelectorAll<HTMLElement>('[data-testid="group-stripe"]')];
    expect(stripes).toHaveLength(2);
    const probe = document.createElement('span');
    probe.style.backgroundColor = TAG_COLOR_HEX[groupColor('g1', null)];
    expect(stripes[0].style.backgroundColor).toBe(probe.style.backgroundColor);
  } finally {
    act(() => root.unmount());
    state.rows = previous;
    useRowOptions.setState({ options: Object.fromEntries(ROW_OPTIONS.map((o) => [o, false])) as never });
  }
});

it('modo Conversas: a da bancada não aparece, nem viva nem pela entrada dela no arquivo', async () => {
  const previous = state.rows;
  state.rows = [{ serverId: 'casa', name: 'minha', state: 'idle', last_activity: 9 },
    { serverId: 'casa', name: 'tarefa', state: 'working', last_activity: 8, bench_env: 'clean', jsonl: '/t/abc.jsonl' }] as never;
  state.loadArchive.mockResolvedValueOnce([{ session_id: 'abc', project: 'p', preview: 'pedido da tarefa', mtime: 5 }] as never);
  const host = document.createElement('div');
  const root = createRoot(host);
  try {
    await act(async () => root.render(createElement(ConversationList, { header: createElement('div'), onClose: () => {} })));
    expect(host.querySelector('button[aria-label^="minha,"]')).not.toBeNull();
    expect(host.querySelector('button[aria-label^="tarefa,"]')).toBeNull();
    expect(host.textContent).not.toContain('pedido da tarefa');
  } finally {
    act(() => root.unmount());
    state.rows = previous;
  }
});

it('conversa fechada mostra a marca do agente dela, e a do Claude quando o servidor antigo não diz', async () => {
  state.loadArchive.mockResolvedValueOnce([
    { session_id: 'c1', project: 'p', preview: 'do codex', mtime: 5, provider: 'codex' },
    { session_id: 'k1', project: 'p', preview: 'do kimi', mtime: 4, provider: 'kimi' },
    { session_id: 'v1', project: 'p', preview: 'antiga', mtime: 3 },
  ] as never);
  const host = document.createElement('div');
  const root = createRoot(host);
  try {
    await act(async () => root.render(createElement(ConversationList, { header: createElement('div'), onClose: () => {} })));
    const glyph = (title: string) => host.querySelector(`button[aria-label^="${title}"] [data-provider]`)?.getAttribute('data-provider');
    expect(['do codex', 'do kimi', 'antiga'].map(glyph)).toEqual(['codex', 'kimi', 'claude']);
  } finally { act(() => root.unmount()); }
});

it('ignora inactive -> active e só recarrega o arquivo após retorno real de background', async () => {
  state.loadArchive.mockClear();
  const host = document.createElement('div');
  const root = createRoot(host);
  try {
    await act(async () => root.render(createElement(ConversationList, { header: createElement('div'), onClose: () => {} })));
    expect(state.loadArchive).toHaveBeenCalledTimes(1);

    await act(async () => {
      state.appStateListener?.('inactive');
      state.appStateListener?.('active');
    });
    expect(state.loadArchive).toHaveBeenCalledTimes(1);

    await act(async () => {
      state.appStateListener?.('background');
      state.appStateListener?.('inactive');
      state.appStateListener?.('active');
    });
    expect(state.loadArchive).toHaveBeenCalledTimes(2);
  } finally {
    act(() => root.unmount());
  }
});
