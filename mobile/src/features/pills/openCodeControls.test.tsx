// @vitest-environment happy-dom
import { act, createElement, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useModelControl } from './modelControl';
import { useEffortControl } from './effortControl';
import { usePermissionControl } from './permissionControl';
import type { Chosen } from './pills';
import { useServers } from '../../stores/servers';
import { useSessions } from '../../stores/sessions';
import { _resetChatsForTests } from '../../stores/chat';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const api = vi.hoisted(() => ({ models: vi.fn(), setModel: vi.fn(), modes: vi.fn(), setMode: vi.fn() }));
vi.mock('@hangar/core', async original => ({
  ...await original<typeof import('@hangar/core')>(),
  getOpenCodeModels: api.models, setOpenCodeModel: api.setModel,
  getPermissionModes: api.modes, setPermissionMode: api.setMode,
}));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, set: () => {} }) }));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {} }));

const server = { id: 'own', label: 'Own', baseUrl: 'http://owner.test', token: 'test' };
const roots: Root[] = [];
// O mesmo nome existe em dois provedores: só o id diz qual é.
const catalog = { current: 'openai/gpt-x', effort: 'low', models: [
  { id: 'openai/gpt-x', name: 'GPT X', efforts: ['low', 'high'] },
  { id: 'proxy/gpt-x', name: 'GPT X', efforts: ['medium'] },
] };

function SettingsHarness() {
  const [chosen, setChosen] = useState<Chosen>({});
  const model = useModelControl({ serverId: server.id, name: 'oc', provider: 'opencode', chosen, onChosen: setChosen, close: () => {} });
  const effort = useEffortControl({ serverId: server.id, name: 'oc', provider: 'opencode', model: model.model, chosen, onChosen: setChosen, close: () => {} });
  return createElement('div', null,
    createElement('output', null, `${model.display}|${effort.value}|${effort.hidden}`),
    createElement('button', { onClick: () => { void model.load(); void effort.load(); } }, 'load'),
    ...model.items.map(item => createElement('button', { key: item.id, 'data-kind': 'model', 'aria-pressed': !!item.selected, onClick: () => void model.select(item) }, item.id)),
    ...effort.items.map(item => createElement('button', { key: `e:${item.label}`, 'data-kind': 'effort', 'aria-pressed': !!item.selected, onClick: () => void effort.select(item.label) }, item.label)));
}

function ModeHarness() {
  const mode = usePermissionControl({ serverId: server.id, name: 'oc', provider: 'opencode' });
  return createElement('div', null,
    createElement('output', null, `${mode.enabled}:${mode.current}:${mode.canProbe}`),
    ...mode.options.map(option => createElement('button', { key: option, onClick: () => void mode.select(option) }, option)));
}

async function mount(component: () => ReturnType<typeof createElement>) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.push(root);
  await act(async () => root.render(createElement(component)));
  return container;
}
const buttons = (container: HTMLElement) => [...container.querySelectorAll<HTMLButtonElement>('button')];
const click = (container: HTMLElement, label: string) => act(async () => buttons(container).find(b => b.textContent === label)!.click());
const shown = (container: HTMLElement) => container.querySelector('output')!.textContent;
const pressed = (container: HTMLElement, kind: string) =>
  buttons(container).filter(b => b.dataset.kind === kind && b.getAttribute('aria-pressed') === 'true').map(b => b.textContent);

beforeEach(() => {
  vi.resetAllMocks();
  useServers.setState({ servers: [server], activeId: server.id, ready: true, vaultReadable: true, aviso: null });
  useSessions.setState({ rows: [{ name: 'oc', state: 'idle', provider: 'opencode', model: 'openai/gpt-x', effort: 'low',
    serverId: server.id, serverLabel: server.label, serverColor: '#00f' }] });
  vi.stubGlobal('fetch', vi.fn(() => { throw new Error('unexpected-network'); }));
});
afterEach(async () => {
  await act(async () => roots.splice(0).forEach(root => root.unmount()));
  useSessions.setState({ rows: [] });
  _resetChatsForTests();
  vi.unstubAllGlobals();
});

it('OpenCode: o modelo é marcado e trocado pelo id, e o esforço volta ao do modelo novo', async () => {
  api.models.mockResolvedValue(catalog);
  api.setModel.mockResolvedValue({ ok: true, current: 'proxy/gpt-x', effort: 'medium' });
  const container = await mount(SettingsHarness);
  expect(shown(container)).toBe('gpt-x|low|false');
  await click(container, 'load');
  expect(pressed(container, 'model')).toEqual(['openai/gpt-x']);
  expect(pressed(container, 'effort')).toEqual(['low']);
  await click(container, 'proxy/gpt-x');
  expect(api.setModel).toHaveBeenCalledExactlyOnceWith('oc', { model: 'proxy/gpt-x' }, server);
  expect(pressed(container, 'model')).toEqual(['proxy/gpt-x']);
  expect(shown(container)).toBe('gpt-x|medium|false');
});

it('OpenCode: trocar o esforço não manda o modelo', async () => {
  api.models.mockResolvedValue(catalog);
  api.setModel.mockResolvedValue({ ok: true, current: 'openai/gpt-x', effort: 'high' });
  const container = await mount(SettingsHarness);
  await click(container, 'load');
  await click(container, 'high');
  expect(api.setModel).toHaveBeenCalledExactlyOnceWith('oc', { effort: 'high' }, server);
  expect(pressed(container, 'effort')).toEqual(['high']);
  expect(shown(container)).toBe('gpt-x|high|false');
});

it('OpenCode: os modos são os que o servidor diz, sem sonda, também sem modo escolhido', async () => {
  api.modes.mockResolvedValue({ current: null, modes: ['manual', 'acceptEdits', 'plan', 'bypassPermissions'], sondavel: false, previous_non_plan: null });
  api.setMode.mockResolvedValue({ mode: 'plan', current: 'plan', previous_non_plan: null });
  const container = await mount(ModeHarness);
  await act(async () => Promise.resolve());
  expect(api.modes).toHaveBeenCalledWith('oc', false, server);
  expect(shown(container)).toBe('true:null:false');
  expect(buttons(container).map(b => b.textContent)).toEqual(['manual', 'acceptEdits', 'plan', 'bypassPermissions']);
  await click(container, 'plan');
  expect(api.setMode).toHaveBeenCalledExactlyOnceWith('oc', 'plan', server);
  expect(shown(container)).toBe('true:plan:false');
});
