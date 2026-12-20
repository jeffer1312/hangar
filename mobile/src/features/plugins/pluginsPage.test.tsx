// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { PluginsChange, PluginsState, Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const calls = vi.hoisted(() => ({ get: vi.fn(), update: vi.fn(), details: vi.fn(), id: '' }));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getPluginsForServer: calls.get,
  updateMarketplaceForServer: calls.update,
  getPluginDetailsForServer: calls.details,
}));
vi.mock('../../stores/servers', () => ({
  useServers: Object.assign((selector: (s: { active: () => Server }) => unknown) => selector({ active: () => a }),
    { getState: () => ({ active: () => a }) }),
}));
vi.mock('expo-router', () => ({ Stack: { Screen: () => null }, useRouter: () => ({ push: vi.fn(), back: vi.fn() }), useFocusEffect: () => {},
  useLocalSearchParams: () => ({ id: calls.id }) }));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../config/SectionTabs', () => ({
  SectionTabs: ({ tabs, onPick }: { tabs: Array<{ key: string; label: string }>; onPick: (k: string) => void }) =>
    createElement('nav', null, ...tabs.map((t) => createElement('button', { key: t.key, 'aria-label': t.label, onClick: () => onPick(t.key) }, t.label))),
}));
vi.mock('./parts', () => ({
  useLiveClaudeCount: () => 0,
  checkedLabel: () => '',
  shortDate: () => '',
  ReopenBanner: () => null,
  InstalledPluginRow: () => null,
  PluginListCell: ({ children }: { children: ReactNode }) => children,
  RowButton: () => null,
  PluginRow: ({ title }: { title: string }) => createElement('p', null, title),
  PluginsField: ({ value, onChangeText, placeholder }: { value: string; onChangeText: (t: string) => void; placeholder: string }) =>
    createElement('input', { 'aria-label': placeholder, value, onInput: (e: { currentTarget: HTMLInputElement }) => onChangeText(e.currentTarget.value) }),
}));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: () => null }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => children }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: () => {}, success: () => {}, error: () => {} } }));

import Plugins from '../../../app/config/plugins';
import Plugin from '../../../app/config/plugin';
import { usePlugins } from './store';

const state = {
  plugins: [], checked_at: null,
  marketplaces: [{ name: 'mk', builtin: false, source_label: 'org/mk', auto_update: false, auto_update_editable: true, last_updated: null }],
} as unknown as PluginsState;
const roots = new Set<Root>();
async function mount(page: () => ReactNode = Plugins) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(createElement(page)));
  return container;
}
async function unmountAll() {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
}
const byLabel = (c: HTMLElement, label: string) => c.querySelector<HTMLElement>(`[aria-label="${label}"]`)!;

beforeEach(() => {
  vi.resetAllMocks();
  calls.get.mockResolvedValue(state);
});
afterEach(unmountAll);

describe('Plugins: sair e voltar', () => {
  it('a falha de uma atualização que chegou com a tela fechada aparece ao voltar, com a aba e o endereço digitado', async () => {
    let fail: (e: Error) => void = () => {};
    calls.update.mockReturnValue(new Promise<PluginsChange>((_, reject) => { fail = reject; }));
    const first = await mount();
    await act(async () => byLabel(first, m.plugins_tab_marketplaces()).click());
    await act(async () => {
      const input = byLabel(first, m.plugins_marketplace_placeholder()) as HTMLInputElement;
      input.value = 'org/novo';
      input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => byLabel(first, `${m.plugins_update()} mk`).click());
    expect(calls.update).toHaveBeenCalledWith(a, 'mk');
    await unmountAll();

    await act(async () => fail(new Error('marketplace fora do ar')));
    const back = await mount();
    expect(back.querySelector('[role="alert"]')?.textContent).toBe('marketplace fora do ar');
    expect((byLabel(back, m.plugins_marketplace_placeholder()) as HTMLInputElement).value).toBe('org/novo');
  });

  it('a falha de um plugin aparece no detalhe dele e na lista, não no detalhe de outro', async () => {
    const plugin = (id: string, name: string) => ({ id, name, version: '1.0.0', available_version: '1.1.0', update_known: true, last_updated: null,
      marketplace: 'mk', description: '', notes: [], enabled: true });
    calls.details.mockResolvedValue({ inventory: { skills: 0, agents: 0, hooks: 0, mcp: 0, lsp: 0 }, always_on_tokens: null });
    usePlugins.setState({ serverKey: `${a.id}|${a.baseUrl}|${a.token}`,
      state: { ...state, plugins: [plugin('x@mk', 'X'), plugin('y@mk', 'Y')] } as unknown as PluginsState,
      busy: null, actionError: 'falhou X', actionErrorKey: 'x@mk:update' });
    try {
      calls.id = 'y@mk';
      const other = await mount(Plugin);
      expect(other.querySelector('[role="alert"]')).toBeNull();
      await unmountAll();
      calls.id = 'x@mk';
      const own = await mount(Plugin);
      expect(own.querySelector('[role="alert"]')?.textContent).toBe('falhou X');
    } finally { usePlugins.setState(usePlugins.getInitialState()); }
  });
});
