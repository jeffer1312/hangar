// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { AppState, type AppStateStatus } from 'react-native';
import type { LiveVoiceDestination } from './liveVoiceStore';
import type { LiveVoiceSheetProps, LiveVoiceView } from './LiveVoiceSheet';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const harness = vi.hoisted(() => ({
  params: { server: 'saved-a', name: 'session / a' } as { server?: string; name?: string },
  segments: ['s', '[server]', '[name]'] as string[],
  replace: vi.fn(), push: vi.fn(), start: vi.fn(), stop: vi.fn(), setRoute: vi.fn(), foreground: vi.fn(),
  loadSettings: vi.fn(), openFor: vi.fn(), selectServer: vi.fn(), reconcile: vi.fn(), dismissed: vi.fn(), ensureActive: vi.fn(),
  navigate: null as ((destination: LiveVoiceDestination) => void) | null,
  sheetRenders: 0,
  focused: true,
  routeBase: null as string | null,
}));
vi.mock('../../net/routeBase', () => ({
  useRouteBase: (server: { baseUrl?: string } | null | undefined) => harness.routeBase ?? server?.baseUrl ?? '',
}));
vi.mock('expo-router', () => {
  const router = { replace: harness.replace, push: harness.push };
  return { useRouter: () => router, useSegments: () => harness.segments, useGlobalSearchParams: () => harness.params, useIsFocused: () => harness.focused };
});
vi.mock('../../stores/servers', async () => {
  const { create } = await import('zustand');
  return { useServers: create(() => ({ servers: [], ensureActive: harness.ensureActive })) };
});
vi.mock('./liveVoiceStore', async () => {
  const { create } = await import('zustand');
  return { useLiveVoice: create(() => ({
    open: false, view: {} as LiveVoiceView, settingsByServer: {},
    start: harness.start, stop: harness.stop, setRoute: harness.setRoute, setForeground: harness.foreground,
    loadSettings: harness.loadSettings, openFor: harness.openFor, selectServer: harness.selectServer, reconcileServers: harness.reconcile,
    dismiss: harness.dismissed, toggleMute: vi.fn(), setMode: vi.fn(), retry: vi.fn(), saveSettings: vi.fn(), openSettings: vi.fn(), forgetMemory: vi.fn(),
    registerNavigation(navigate: (destination: LiveVoiceDestination) => void) {
      harness.navigate = navigate;
      return () => { if (harness.navigate === navigate) harness.navigate = null; };
    },
  })) };
});
vi.mock('./LiveVoiceSheet', () => ({ LiveVoiceSheet: ({ open, onStop, servers, serverId, onSelectServer }: LiveVoiceSheetProps) => (harness.sheetRenders++, open)
  ? <><button aria-label="stop-call" onClick={onStop} />
    {(servers ?? []).map(server => <button key={server.id} aria-label={`voice-${server.id}`}
      aria-pressed={server.id === serverId} onClick={() => onSelectServer(server.id)}>{server.label}</button>)}</> : null }));
vi.mock('./LiveVoiceButton', async () => {
  const { useContext } = await import('react');
  const { WorkingMarkPaused } = await import('../../ui/WorkingMark');
  return { LiveVoiceButton: function MockButton({ visible, onPress, error }: { visible: boolean; onPress(): void; error: boolean }) {
    const paused = useContext(WorkingMarkPaused);
    return visible ? <button aria-label="open-call" data-error={error} data-paused={String(paused)} onClick={onPress} /> : null;
  } };
});

import { useServers } from '../../stores/servers';
import { useLiveVoice } from './liveVoiceStore';
import { LiveVoiceRoot } from './LiveVoiceRoot';
import { LiveVoiceChatButton } from './LiveVoiceChatButton';

const a = { id: 'saved-a', label: 'a', baseUrl: 'https://a.example', token: 'a-token' };
const b = { id: 'saved-b', label: 'b', baseUrl: 'https://b.example', token: 'b-token' };
const idle = (): LiveVoiceView => ({ phase: 'idle', serverLabel: '', state: null, error: null, muted: false,
  levels: { input: 0, output: 0 }, liveSince: null,
  settings: { loading: false, reply: null, error: null, saving: false, saveError: null, accounts: [], models: [], modelsError: null },
  memory: { loading: false, entries: [], error: null, forgetError: null } });

const roots = new Set<Root>();
async function mount(element: ReactNode) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(element));
  return { container, root };
}
const button = (container: HTMLElement, label: string) => container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!;

beforeEach(() => {
  vi.clearAllMocks();
  harness.ensureActive.mockReturnValue(true);
  harness.params = { server: a.id, name: 'session / a' };
  harness.segments = ['s', '[server]', '[name]'];
  harness.navigate = null;
  harness.focused = true;
  act(() => {
    useServers.setState({ servers: [a, b], activeId: b.id });
    useLiveVoice.setState({ open: false, view: idle(), settingsByServer: {} });
  });
});
afterEach(async () => {
  await act(async () => { for (const root of roots) root.unmount(); });
  roots.clear();
  vi.restoreAllMocks();
});

test('nível de áudio a 10 Hz não redesenha a folha da chamada', async () => {
  act(() => useLiveVoice.setState({ view: { ...idle(), phase: 'live', serverLabel: a.label } }));
  await mount(<LiveVoiceRoot />);
  const before = harness.sheetRenders;
  for (let i = 1; i <= 5; i++) {
    act(() => useLiveVoice.setState(state => ({ view: { ...state.view, levels: { input: i / 10, output: 0 } } })));
  }
  expect(harness.sheetRenders).toBe(before);
});

test('seleção da voz recebe só próprios habilitados e usa setter sem alterar servidor global', async () => {
  act(() => {
    useServers.setState({ servers: [a, b, { ...a, id: 'guest', invite: true }, { ...a, id: 'ended', inviteEnded: true },
      { ...a, id: 'removed', removed: true }, { ...a, id: 'disabled', disabled: true }, { ...a, id: 'no-token', token: '' }], activeId: a.id });
    useLiveVoice.setState({ open: true, server: b, view: { ...idle(), serverLabel: b.label } });
  });
  const { container } = await mount(<LiveVoiceRoot />);
  expect([...container.querySelectorAll('button[aria-label^="voice-"]')].map(el => el.textContent)).toEqual(['a', 'b']);
  expect(button(container, `voice-${b.id}`).getAttribute('aria-pressed')).toBe('true');
  await act(async () => button(container, `voice-${a.id}`).click());
  expect(harness.selectServer).toHaveBeenCalledExactlyOnceWith(a.id);
  expect(harness.ensureActive).not.toHaveBeenCalled();
  expect(useServers.getState().activeId).toBe(a.id);
});

test('navegação usa pathname tipado com params, e só a rota refletida publica a tela', async () => {
  const { root } = await mount(<LiveVoiceRoot />);
  expect(harness.setRoute).toHaveBeenLastCalledWith({ serverId: a.id, name: 'session / a', kind: 'chat' });
  harness.setRoute.mockClear();
  await act(async () => harness.navigate!({ kind: 'session', serverId: b.id, name: 'escaped / ? name' }));
  expect(harness.replace).toHaveBeenLastCalledWith({ pathname: '/s/[server]/[name]', params: { server: b.id, name: 'escaped / ? name' } });
  expect(harness.setRoute).not.toHaveBeenCalled();
  harness.params = { server: b.id, name: 'escaped / ? name' };
  await act(async () => root.render(<LiveVoiceRoot />));
  expect(harness.setRoute).toHaveBeenLastCalledWith({ serverId: b.id, name: 'escaped / ? name', kind: 'chat' });
  await act(async () => harness.navigate!({ kind: 'session', serverId: b.id, name: 'escaped / ? name', panel: 'activity' }));
  expect(harness.push).toHaveBeenLastCalledWith({ pathname: '/s/[server]/[name]/activity', params: { server: b.id, name: 'escaped / ? name' } });
  await act(async () => root.unmount());
  roots.delete(root);
  expect(harness.navigate).toBeNull();
});

test('configurações de A com B ativo alinham destino explicitamente; servidor ausente não navega', async () => {
  await mount(<LiveVoiceRoot />);
  harness.ensureActive.mockImplementation((id: string) => { useServers.setState({ activeId: id }); return true; });
  await act(async () => harness.navigate!({ kind: 'settings', serverId: a.id, section: 'voice' }));
  expect(harness.ensureActive).toHaveBeenCalledWith(a.id);
  expect(useServers.getState().activeId).toBe(a.id);
  expect(harness.push).toHaveBeenLastCalledWith('/config/voice');
  harness.push.mockClear();
  harness.ensureActive.mockReturnValue(false);
  await act(async () => harness.navigate!({ kind: 'settings', serverId: b.id, section: null }));
  expect(harness.push).not.toHaveBeenCalled();
});

test('AppState não encerra chamada; sem botão flutuante, o painel aberto pelo topo encerra, inclusive em convite', async () => {
  let onAppState: ((value: AppStateStatus) => void) | undefined;
  const remove = vi.fn();
  vi.spyOn(AppState, 'addEventListener').mockImplementation((_event, listener) => {
    onAppState = listener; return { remove };
  });
  act(() => {
    useServers.setState({ servers: [a, { ...b, invite: true }] });
    useLiveVoice.setState({ view: { ...idle(), phase: 'live', serverLabel: a.label } });
  });
  const { container, root } = await mount(<LiveVoiceRoot />);
  await act(async () => onAppState!('background'));
  expect(harness.foreground).toHaveBeenLastCalledWith(false);
  expect(harness.stop).not.toHaveBeenCalled();
  await act(async () => onAppState!('active'));
  expect(harness.foreground).toHaveBeenLastCalledWith(true);
  expect(button(container, 'open-call')).toBeNull();
  act(() => useLiveVoice.setState({ open: true }));
  await act(async () => button(container, 'stop-call').click());
  expect(harness.stop).toHaveBeenCalledOnce();
  await act(async () => root.unmount());
  roots.delete(root);
  expect(remove).toHaveBeenCalledOnce();
});

test('fora das telas com botão no topo, a chamada aberta ganha o botão flutuante', async () => {
  harness.segments = ['config'];
  act(() => useLiveVoice.setState({ view: { ...idle(), phase: 'live', serverLabel: a.label } }));
  const { container } = await mount(<LiveVoiceRoot />);
  await act(async () => button(container, 'open-call').click());
  expect(useLiveVoice.getState().open).toBe(true);
  expect(button(container, 'open-call')).toBeNull();
});

test('barras do botão da conversa param quando outra tela cobre a conversa', async () => {
  act(() => useLiveVoice.setState({ view: { ...idle(), phase: 'live', serverLabel: a.label } }));
  const { container, root } = await mount(<LiveVoiceChatButton serverId={a.id} name="session-a" />);
  expect(button(container, 'open-call').getAttribute('data-paused')).toBe('false');
  harness.focused = false;
  await act(async () => root.render(<LiveVoiceChatButton serverId={a.id} name="session-a" />));
  expect(button(container, 'open-call').getAttribute('data-paused')).toBe('true');
});

test('botão flutuante para as barras sob o painel da sessão, que abre como folha por cima dele', async () => {
  act(() => useLiveVoice.setState({ view: { ...idle(), phase: 'live', serverLabel: a.label } }));
  harness.segments = ['config'];
  const { container, root } = await mount(<LiveVoiceRoot />);
  expect(button(container, 'open-call').getAttribute('data-paused')).toBe('false');
  harness.segments = ['s', '[server]', '[name]', 'activity'];
  await act(async () => root.render(<LiveVoiceRoot />));
  expect(button(container, 'open-call').getAttribute('data-paused')).toBe('true');
});

test('botão da conversa usa A com B ativo; falha de settings continua visível e convite não liga', async () => {
  act(() => useLiveVoice.setState({ settingsByServer: { [a.id]: { server: a, view: { ...idle().settings, error: 'settings_failed' } } } }));
  const { container, root } = await mount(<LiveVoiceChatButton serverId={a.id} name="session-a" />);
  expect(harness.loadSettings).toHaveBeenCalledWith(a);
  expect(button(container, 'open-call').getAttribute('data-error')).toBe('true');
  await act(async () => button(container, 'open-call').click());
  expect(harness.openFor).toHaveBeenCalledWith(a.id, 'session-a');
  harness.loadSettings.mockClear();
  await act(async () => {
    useServers.setState({ servers: [a, { ...b, invite: true }] });
    root.render(<LiveVoiceChatButton serverId={b.id} name="guest" />);
  });
  expect(button(container, 'open-call')).toBeNull();
  expect(harness.loadSettings).not.toHaveBeenCalled();
});

test('recarrega settings quando a rota ativa muda (ex.: externa → rede local)', async () => {
  harness.routeBase = a.baseUrl;
  try {
    act(() => useLiveVoice.setState({ settingsByServer: { [a.id]: { server: a, view: { ...idle().settings, error: 'tls_error' } } } }));
    const { root } = await mount(<LiveVoiceChatButton serverId={a.id} name="session-a" />);
    expect(harness.loadSettings).toHaveBeenCalledTimes(1);
    expect(harness.loadSettings).toHaveBeenCalledWith(a);
    harness.loadSettings.mockClear();

    harness.routeBase = 'http://192.168.1.5:8765';
    await act(async () => root.render(<LiveVoiceChatButton serverId={a.id} name="session-a" />));
    expect(harness.loadSettings).toHaveBeenCalledTimes(1);
    expect(harness.loadSettings).toHaveBeenCalledWith(a);
  } finally {
    harness.routeBase = null;
  }
});
