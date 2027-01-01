// @vitest-environment happy-dom
import { act, useEffect, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { AppState, type AppStateStatus, type View } from 'react-native';
import type { LiveVoiceState } from '@hangar/core';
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
  reduced: true,
  routeBase: null as string | null,
}));
vi.mock('react-native-reanimated', async (original) => ({ ...await original<typeof import('react-native-reanimated')>(), useReducedMotion: () => harness.reduced }));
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
    locateSession: ({ name }: { name: string }) => ({ serverId: 'saved-a', name }),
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
import { registerVoiceOrb, useVoiceRow } from './voiceAnchors';
import { BEAM_MS, useVoiceOrb, voiceRowKey } from './voiceOrbStore';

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
  harness.reduced = true;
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

test('nível de áudio a 10 Hz e troca de quem fala não redesenham a folha da chamada', async () => {
  act(() => useLiveVoice.setState({ view: { ...idle(), phase: 'live', serverLabel: a.label } }));
  await mount(<LiveVoiceRoot />);
  const before = harness.sheetRenders;
  for (let i = 1; i <= 5; i++) {
    act(() => useLiveVoice.setState(state => ({ view: { ...state.view, levels: { input: i / 10, output: 0 } } })));
  }
  expect(useVoiceOrb.getState().look?.form).toBe('listen');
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

test('AppState não encerra chamada; o painel aberto pelo topo encerra, inclusive em convite', async () => {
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
  act(() => useLiveVoice.setState({ open: true }));
  await act(async () => button(container, 'stop-call').click());
  expect(harness.stop).toHaveBeenCalledOnce();
  await act(async () => root.unmount());
  roots.delete(root);
  expect(remove).toHaveBeenCalledOnce();
});

const voiceState = (patch: Partial<LiveVoiceState> = {}): LiveVoiceState => ({ phase: 'live', mode: 'direct', activity: 'idle', draft: null, error: null, plan: null,
  effective: null, context: null, limits: { five_hour: null, seven_day: null }, backstage: [], thought: '', action: null, followed: [], server: 'a', client: 'mobile', done: [], ...patch });
const did = (id: number) => ({ id, text: `feito ${id}`, asked: null, at: 0, session: null });
const setView = (patch: Partial<LiveVoiceView>) => act(async () => useLiveVoice.setState((s) => ({ view: { ...s.view, ...patch } })));

test('a orbe segue a chamada pelas telas e some com ela', async () => {
  const { root } = await mount(<LiveVoiceRoot />);
  expect(useVoiceOrb.getState().look).toBeNull();
  await setView({ phase: 'live', state: voiceState() });
  expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'idle' }, place: 'screen', born: true });
  harness.segments = ['config'];
  await act(async () => root.render(<LiveVoiceRoot />));
  expect(useVoiceOrb.getState().place).toBe('root');
  harness.segments = ['s', '[server]', '[name]', 'activity'];
  await act(async () => root.render(<LiveVoiceRoot />));
  expect(useVoiceOrb.getState().place).toBe('covered');
  await setView({ phase: 'closed' });
  expect(useVoiceOrb.getState()).toMatchObject({ look: null, born: false });
});

test('com a folha aberta a orbe espera para nascer', async () => {
  act(() => useLiveVoice.setState({ open: true }));
  await mount(<LiveVoiceRoot />);
  await setView({ phase: 'connecting' });
  expect(useVoiceOrb.getState().born).toBe(false);
  await act(async () => useLiveVoice.setState({ open: false }));
  expect(useVoiceOrb.getState().born).toBe(true);
});

test('o visto só aparece para o que foi feito depois de a chamada abrir', async () => {
  vi.useFakeTimers();
  try {
    await mount(<LiveVoiceRoot />);
    await setView({ phase: 'live', state: voiceState({ done: [did(1)] }) });
    expect(useVoiceOrb.getState().look?.form).toBe('idle');
    await setView({ state: voiceState({ done: [did(2), did(1)] }) });
    expect(useVoiceOrb.getState().look).toMatchObject({ form: 'ok', title: 'feito 2' });
    await setView({ state: voiceState({ done: [did(2), did(1)], thought: 'x' }) });
    await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
    expect(useVoiceOrb.getState().look?.form).toBe('idle');
  } finally { vi.useRealTimers(); }
});

const closing = { id: 1, action: 'close', text: 'Fechando a sessão teste', session: { server: '', name: 'teste' } };
const closed = { ...did(2), text: 'Fechou a sessão teste', session: closing.session };
/** Uma peça da tela com lugar conhecido: o navegador do teste não mede. */
const placed = (x: number, y: number, w: number, h: number) =>
  ({ measureInWindow: (done: (x: number, y: number, w: number, h: number) => void) => done(x, y, w, h) }) as unknown as View;
function Row({ name }: { name: string }) {
  const { ref } = useVoiceRow(a.id, name);
  useEffect(() => { ref(placed(0, 100, 300, 60)); }, [ref]);
  return null;
}

test('a ação em andamento acende a linha até acabar; a que falhou apaga sem visto', async () => {
  await mount(<LiveVoiceRoot />);
  await setView({ phase: 'live', state: voiceState({ doing: closing }) });
  expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'act', title: closing.text }, reachedRow: voiceRowKey(a.id, 'teste') });
  await setView({ state: voiceState({ doing: { ...closing } }) });
  expect(useVoiceOrb.getState()).toMatchObject({ reachedRow: voiceRowKey(a.id, 'teste'), reachedClosing: true });
  await setView({ state: voiceState({ doing: null }) });
  expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'idle' }, reachedRow: null });
});

test('ação rápida: a luz sai no começo e chega antes do visto', async () => {
  harness.reduced = false;
  const forget = registerVoiceOrb({ current: placed(150, 600, 80, 80) });
  vi.useFakeTimers();
  try {
    await mount(<><LiveVoiceRoot /><Row name="teste" /></>);
    await setView({ phase: 'live', state: voiceState({ doing: closing }) });
    const { beam } = useVoiceOrb.getState();
    expect(beam).toMatchObject({ from: { x: 190, y: 640 }, to: { y: 130 } });
    expect(useVoiceOrb.getState().reachedRow).toBeNull();
    await setView({ state: voiceState({ doing: null, done: [closed] }) });
    expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'act', title: closing.text }, beam: { id: beam!.id } });
    await act(async () => { await vi.advanceTimersByTimeAsync(BEAM_MS); });
    expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'ok', title: closed.text }, reachedRow: voiceRowKey(a.id, 'teste') });
    await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
    expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'idle' }, reachedRow: null });
  } finally { forget(); vi.useRealTimers(); }
});

test('a linha fora da vista acende sem viagem e não segura o visto', async () => {
  harness.reduced = false;
  const forget = registerVoiceOrb({ current: placed(150, 600, 80, 80) });
  try {
    await mount(<LiveVoiceRoot />);
    await setView({ phase: 'live', state: voiceState({ doing: closing }) });
    expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'act' }, beam: null, reachedRow: voiceRowKey(a.id, 'teste') });
    await setView({ state: voiceState({ doing: null, done: [closed] }) });
    expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'ok', title: closed.text }, beam: null });
  } finally { forget(); }
});

test('servidor antigo, sem a ação em andamento: a luz sai quando ela termina', async () => {
  harness.reduced = false;
  const forget = registerVoiceOrb({ current: placed(150, 600, 80, 80) });
  vi.useFakeTimers();
  try {
    await mount(<><LiveVoiceRoot /><Row name="teste" /></>);
    await setView({ phase: 'live', state: voiceState() });
    await setView({ state: voiceState({ done: [closed] }) });
    expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'act', title: closed.text }, beam: { to: { y: 130 } } });
    await act(async () => { await vi.advanceTimersByTimeAsync(BEAM_MS); });
    expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'ok' }, reachedRow: voiceRowKey(a.id, 'teste') });
  } finally { forget(); vi.useRealTimers(); }
});

test('a sessão que a voz não mexeu fica marcada na lista até o aviso sair', async () => {
  await mount(<LiveVoiceRoot />);
  const unfulfilled = { id: 1, text: 'continua aberta', action: null, dismiss: 'ok', session: { server: '', name: 'teste' } };
  await setView({ phase: 'live', state: voiceState({ unfulfilled }) });
  expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'warn' }, warnedRow: voiceRowKey(a.id, 'teste') });
  await setView({ state: voiceState() });
  expect(useVoiceOrb.getState()).toMatchObject({ look: { form: 'idle' }, warnedRow: null });
});

test('barras do botão da conversa param quando outra tela cobre a conversa', async () => {
  act(() => useLiveVoice.setState({ view: { ...idle(), phase: 'live', serverLabel: a.label } }));
  const { container, root } = await mount(<LiveVoiceChatButton serverId={a.id} name="session-a" />);
  expect(button(container, 'open-call').getAttribute('data-paused')).toBe('false');
  harness.focused = false;
  await act(async () => root.render(<LiveVoiceChatButton serverId={a.id} name="session-a" />));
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
