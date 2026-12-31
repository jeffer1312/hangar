// @vitest-environment happy-dom
import { act, createElement, useSyncExternalStore, type ReactNode } from 'react';
import { AppState, type AppStateStatus, type NativeScrollEvent, type NativeSyntheticEvent, type PressableProps, type ScrollViewProps } from 'react-native';
import { createRoot, type Root } from 'react-dom/client';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { healthOf, intlLocale, peerIds, type EventSourceLike, type Server, type StatusSnapshot } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const FIXTURE = JSON.parse(readFileSync(join(__dirname, '../../../../crates/hangar-api/tests/fixtures/status.json'), 'utf8')) as StatusSnapshot;
const a: Server = { id: 'a', label: 'Casa', baseUrl: 'https://a.test', token: 'ta' };
const b: Server = { id: 'b', label: 'Notebook', baseUrl: 'https://b.test', token: 'tb' };
const vps: Server = { id: 'vps', label: 'VPS', baseUrl: 'https://vps.test', token: 'tv' };

type Bucket = { server: Server; error: string | null; offlineSince?: number };
const calls = vi.hoisted(() => ({
  getStatus: vi.fn(), getPeerStatus: vi.fn(), openStream: vi.fn(), parked: vi.fn(), reconnect: vi.fn(), push: vi.fn(), setParams: vi.fn(),
  hardwareBack: undefined as undefined | (() => boolean),
  params: {} as { jump?: string; machine?: string }, paramsListeners: new Set<() => void>(), pathname: '/',
  servers: [] as Server[], activeId: null as string | null, byServer: [] as Bucket[],
}));

vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getStatus: calls.getStatus,
  getPeerStatus: calls.getPeerStatus,
  openStatusStream: calls.openStream,
  isServerParked: calls.parked,
  registrarDiag: () => {},
}));
vi.mock('../../stores/servers', () => ({
  useServers: (selector: (s: { servers: Server[]; activeId: string | null }) => unknown) => selector({ servers: calls.servers, activeId: calls.activeId }),
}));
vi.mock('../../stores/sessions', () => ({
  useSessions: Object.assign((selector: (s: { byServer: Bucket[] }) => unknown) => selector({ byServer: calls.byServer }),
    { getState: () => ({ retain: () => () => {}, reconnect: calls.reconnect }) }),
}));
vi.mock('expo-router', async () => {
  const { useEffect } = await import('react');
  // Como o real: trocar o parâmetro redesenha quem o lê.
  const router = {
    push: (path: string) => calls.push(path),
    setParams: (p: typeof calls.params) => { calls.setParams(p); calls.params = { ...calls.params, ...p }; calls.paramsListeners.forEach((l) => l()); },
  };
  const subscribe = (l: () => void) => { calls.paramsListeners.add(l); return () => { calls.paramsListeners.delete(l); }; };
  return { Stack: { Screen: ({ options }: { options: { headerRight?: () => ReactNode } }) => options.headerRight?.() ?? null }, useFocusEffect: (cb: () => void | (() => void)) => { useEffect(() => cb(), [cb]); },
    useRouter: () => router, usePathname: () => calls.pathname, useLocalSearchParams: () => useSyncExternalStore(subscribe, () => calls.params) };
});
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 0 }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn(async () => true) }));
vi.mock('react-native', async (original) => {
  const rn = await original<typeof import('react-native')>();
  return {
    ...rn,
    BackHandler: {
      ...rn.BackHandler,
      addEventListener: (_event: string, handler: () => boolean) => {
        calls.hardwareBack = handler;
        return { remove: () => { if (calls.hardwareBack === handler) calls.hardwareBack = undefined; } };
      },
    },
    Pressable: ({ onPressIn, onPressOut, ...props }: PressableProps) =>
      createElement(rn.Pressable, { ...props, onMouseDown: onPressIn, onMouseUp: onPressOut } as PressableProps),
    ScrollView: (props: ScrollViewProps) => {
      if (!props.contentOffset) return createElement(rn.ScrollView, props);
      return createElement('div', {
        'data-start': props.contentOffset.y,
        onScroll: (event: React.UIEvent<HTMLDivElement>) => props.onScroll?.({
          nativeEvent: { contentOffset: { x: 0, y: event.currentTarget.scrollTop } },
        } as NativeSyntheticEvent<NativeScrollEvent>),
      }, props.children);
    },
  };
});
vi.mock('react-native-svg', async (original) => ({
  ...await original<typeof import('react-native-svg')>(),
  default: ({ width, children }: { width: number; children: ReactNode }) => createElement('svg', { width }, children),
  Polygon: ({ points }: { points: string }) => createElement('polygon', { points }),
}));
vi.mock('expo-blur', async () => ({ BlurTargetView: (await import('react-native')).View }));
vi.mock('expo-linear-gradient', async () => ({ LinearGradient: (await import('react-native')).View }));
vi.mock('expo-file-system', () => ({ Directory: class {}, File: class {}, Paths: {} }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: () => undefined, getNumber: () => undefined, getBoolean: () => undefined, set: vi.fn(), remove: vi.fn(),
}) }));
vi.mock('../config/InfoNotice', () => ({ InfoNotice: ({ text }: { text: string }) => createElement('p', null, text) }));
vi.mock('lucide-react-native/icons/triangle-alert', () => ({
  default: () => createElement('i', { 'data-warning': true }),
}));
vi.mock('../../ui/AnchoredPanel', () => ({ AnchoredPanel: ({ open, children }: { open: boolean; children: ReactNode }) => (open ? createElement('div', null, children) : null) }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: () => {}, erro: () => {} } }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: () => {}, success: () => {}, error: () => {} } }));
vi.mock('../usage/CostsVisuals', () => ({
  GrowFill: () => null,
  Segmented: ({ options, onChange }: { options: { key: string; label: string }[]; onChange: (k: string) => void }) =>
    createElement('div', null, options.map((o) => createElement('button', { key: o.key, 'aria-label': o.label, onClick: () => onChange(o.key) }, o.label))),
}));
vi.mock('../usage/ReportUI', () => ({
  useChartColors: () => ['#1', '#2', '#3', '#4', '#5', '#6', '#7'],
  Composition: ({ label, items }: { label: string; items: { label: string }[] }) => createElement('div', { 'data-composition': label }, items.map((i) => i.label).join('|')),
}));

import StatusScreen from './StatusScreen';
import { mergedHealth, railItems } from './machines';
import { HealthIcon } from './HealthIcon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { HealthPanel } from './HealthPanel';
import { BANDS, bandsOf, bytes, memoryGroups, pct, sessionRows } from './format';
import { HealthCard, MemoryCard, dayIndex, dayStartOf, weekBounds } from './StatusBlocks';
import { SessionLine, StatusRefresh, minutesBefore } from './StatusParts';
import { STATUS_WATCHDOG_MS, _resetStatusFeedsForTests, keepUnchanged } from './useStatus';

// Servidor de antes das faixas e da lista de sessões: a tela mostra os blocos antigos no lugar.
const OLD: StatusSnapshot = { ...FIXTURE, pc: undefined, sessions: { ...FIXTURE.sessions!, items: undefined } };
const FULL = { light: false };
// O que o servidor manda ao ícone fechado (`icon_of` em `crates/hangar-server/src/status.rs`).
const CLOSED = { light: true, icon: true };
const ICON: StatusSnapshot = {
  generated_at: FIXTURE.generated_at, host: FIXTURE.host, attention: FIXTURE.attention,
  machines: FIXTURE.machines!.map(({ id, label, this_machine, state, outdated, lan }) => ({ id, label, this_machine, state, outdated, lan })),
  pc: { hangar: FIXTURE.pc!.hangar, agents: FIXTURE.pc!.agents, rest: FIXTURE.pc!.rest, hangar_parts: [], rest_top: [], cpu_history: [] },
};

function fakeSource() {
  const listeners = new Map<string, (ev: { data: string }) => void>();
  const source: EventSourceLike & { emit: (type: string, data: string) => void } = {
    addEventListener: (type, fn) => { listeners.set(type, fn); },
    close: vi.fn(),
    onerror: null,
    onopen: null,
    readyState: 1,
    emit: (type, data) => listeners.get(type)?.({ data }),
  };
  return source;
}

const roots = new Set<Root>();
async function mount(node: ReactNode = createElement(StatusScreen)) {
  const container = document.createElement('div');
  const root = createRoot(container);
  roots.add(root);
  await act(async () => root.render(node));
  return container;
}
const button = (c: HTMLElement, label: string) => c.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);

async function tap(c: HTMLElement, label: string) {
  const target = button(c, label);
  expect(target, label).not.toBeNull();
  await act(async () => target!.click());
}

beforeEach(() => {
  vi.resetAllMocks();
  calls.servers = [a];
  calls.activeId = 'a';
  calls.byServer = [{ server: a, error: null }];
  calls.parked.mockReturnValue(false);
  // As outras máquinas da fixture ficam carregando: estes testes são da máquina daqui.
  calls.getPeerStatus.mockReturnValue(new Promise(() => {}));
  calls.params = {};
  calls.pathname = '/';
  _resetStatusFeedsForTests();
});
afterEach(async () => {
  for (const root of roots) await act(async () => root.unmount());
  roots.clear();
  vi.useRealTimers();
});

describe('leituras de Status', () => {
  it('um pico de CPU sem pontos de atenção não acende o aviso do cartão', async () => {
    const health = healthOf({ ...FIXTURE, attention: [], host: { ...FIXTURE.host!, cpu_pct: 86 } });
    const card = await mount(<HealthCard health={health} attention={[]} onJump={vi.fn()} />);
    expect(card.textContent).toBe(m.status_health_ok());
    expect(card.querySelector('[data-warning]')).toBeNull();
  });

  it('mantém o aviso do cartão quando há falha atual', async () => {
    const card = await mount(<HealthCard health={healthOf(FIXTURE)} attention={FIXTURE.attention} onJump={vi.fn()} expanded={false} />);
    expect(card.textContent).toContain(m.status_pop_bad_one());
    expect(card.querySelector('[data-warning]')).not.toBeNull();
  });

  it.each([
    { total: 8, widths: ['12.5%', '12.5%', '25%'] },
    { total: 4, widths: ['25%', '25%', '50%'] },
    { total: 2, widths: ['25%', '25%', '50%'] },
    { total: 0, widths: [] },
  ])('a barra limita as faixas ao total de $total GB e deixa livre a parte não usada', async ({ total, widths }) => {
    const gb = 1024 ** 3;
    const groups = BANDS.map((band, i) => ({ band, bytes: [1, 1, 2][i] * gb, cells: [] }));
    const card = await mount(<MemoryCard groups={groups} used={Math.min(total, 4) * gb} total={total * gb} />);
    const parts = card.querySelectorAll<HTMLElement>('div[style*="overflow: hidden"] > div');
    expect(Array.from(parts, (part) => part.style.width)).toEqual(widths);
  });

  it('não mostra Agora quando o relógio do servidor está adiantado', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at) - 120_000);
    const card = await mount(<StatusRefresh generatedAt={FIXTURE.generated_at} onPress={vi.fn()} />);
    await act(async () => { vi.advanceTimersByTime(10_000); });
    expect(card.querySelector('button')?.getAttribute('aria-valuetext')).toBe(m.status_refresh());
  });

  it.each([
    { cpu: 50, background: 'transparent' },
    { cpu: 51, background: '#eef' },
  ])('no resumo do Clássico, só acima de 50% usa o destaque suave e mantém a curva e o valor ($cpu%)', async ({ cpu, background }) => {
    const s = { ...FIXTURE.sessions!.items![0], cpu_pct: cpu, cpu_series: [30, cpu] };
    const card = await mount(<SessionLine compact s={s} />);
    expect(card.textContent).toContain(pct(cpu));
    expect(card.querySelector('polyline')).not.toBeNull();
    expect(card.querySelector('button')?.style.backgroundColor).toBe(background);
  });
});

describe('tela Status', () => {
  it('mostra todos os PCs próprios conectados no app mesmo sem peers no servidor ativo e sem chamar getPeerStatus', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b, vps];
    calls.byServer = [{ server: a, error: null }, { server: b, error: null }, { server: vps, error: 'offline' }];
    const onlyLocal: StatusSnapshot = { ...FIXTURE, machines: FIXTURE.machines!.filter((x) => x.this_machine) };
    const noteSnap: StatusSnapshot = { ...FIXTURE, attention: [], host: { ...FIXTURE.host!, cpus: 16 } };
    calls.openStream.mockImplementation(() => fakeSource());
    calls.getStatus.mockImplementation((server: Server) => Promise.resolve(server.id === 'b' ? noteSnap : onlyLocal));
    const c = await mount();
    expect(button(c, `Casa, ${m.status_pop_bad_one()}`)).not.toBeNull();
    expect(button(c, 'Notebook')).not.toBeNull();
    expect(button(c, m.mobile_status_machine_unreachable({ name: 'VPS' }))).not.toBeNull();
    expect(calls.getPeerStatus).not.toHaveBeenCalled();
    await tap(c, 'Notebook');
    expect(calls.getStatus).toHaveBeenCalledWith(b, FULL);
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '16' }));
    expect(calls.getPeerStatus).not.toHaveBeenCalled();
  });

  it('mantém o trilho acessível quando o servidor ativo está fora do ar e abre outro PC online', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b];
    calls.byServer = [{ server: a, error: 'offline', offlineSince: Date.now() - 60_000 }, { server: b, error: null }];
    const noteSnap: StatusSnapshot = { ...FIXTURE, attention: [], host: { ...FIXTURE.host!, cpus: 16 } };
    calls.openStream.mockImplementation(() => fakeSource());
    calls.getStatus.mockImplementation((server: Server) => server.id === 'b' ? Promise.resolve(noteSnap) : Promise.reject(new Error('offline')));
    const c = await mount();
    expect(c.textContent).toContain(m.status_down_title({ server: 'Casa' }));
    expect(button(c, 'Notebook')).not.toBeNull();
    await tap(c, 'Notebook');
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '16' }));
  });

  it.each(['tela', 'resumo'])('servidor offline não recebe leitura e botão tenta reconectar (%s)', async (surface) => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b, vps];
    calls.byServer = [{ server: a, error: null }, { server: b, error: null }, { server: vps, error: 'offline' }];
    const source = fakeSource();
    calls.openStream.mockReturnValue(source);
    calls.getStatus.mockResolvedValue(FIXTURE);
    const unavailable = m.mobile_status_machine_unreachable({ name: 'VPS' });
    const c = document.createElement('div');
    const root = createRoot(c);
    roots.add(root);
    if (surface === 'tela') calls.params = { machine: 'vps' };
    await act(async () => root.render(createElement(surface === 'tela' ? StatusScreen : HealthIcon)));
    if (surface === 'resumo') {
      await tap(c, m.status_icon_label());
      await tap(c, unavailable);
      expect(c.textContent).toContain(unavailable);
      await tap(c, m.status_check_availability());
    } else {
      expect(c.textContent).toContain(m.status_down_title({ server: 'VPS' }));
      await tap(c, m.status_retry());
    }
    expect(calls.reconnect).toHaveBeenCalled();
    expect(calls.getStatus.mock.calls.some(([s]) => s.id === 'vps')).toBe(false);
    expect(calls.getPeerStatus).not.toHaveBeenCalled();
  });

  it('nova tentativa no resumo de outro servidor lê direto dele sem usar getPeerStatus', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b];
    calls.byServer = [{ server: a, error: null }, { server: b, error: null }];
    calls.openStream.mockImplementation(() => fakeSource());
    let pending = false;
    let finish!: (value: StatusSnapshot) => void;
    calls.getStatus.mockImplementation((server: Server) => {
      if (server.id === 'a') return Promise.resolve(FIXTURE);
      if (!pending) return Promise.reject(new Error('offline'));
      return new Promise<StatusSnapshot>((resolve) => { finish = resolve; });
    });
    const c = await mount(createElement(HealthIcon));
    await tap(c, m.status_icon_label());
    await tap(c, `Notebook, ${m.status_error_title()}`);
    expect(c.textContent).toContain(m.status_error_title());
    const machine = button(c, `Notebook, ${m.status_error_title()}`);
    expect(machine).not.toBeNull();
    expect(machine?.querySelector('[data-warning]')).toBeNull();
    pending = true;
    await tap(c, m.status_retry());
    expect(button(c, m.status_retry())).toBeNull();
    expect(c.textContent).toContain(m.status_loading());
    await act(async () => finish({ ...FIXTURE, host: { ...FIXTURE.host!, cpus: 16 } }));
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '16' }));
    expect(calls.getPeerStatus).not.toHaveBeenCalled();
  });

  it('preserva período, filtro e ordem entre detalhes e abas da mesma máquina', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b];
    calls.byServer = [{ server: a, error: null }, { server: b, error: null }];
    calls.getStatus.mockImplementation((server: Server) => Promise.resolve(server.id === 'b' ? { ...FIXTURE, attention: [] } : FIXTURE));
    calls.openStream.mockImplementation(() => fakeSource());
    const c = await mount();
    await tap(c, m.status_cpu_1h());
    await tap(c, m.status_memory_title());
    await tap(c, m.native_settings_back());
    expect(c.textContent).toContain(m.status_axis_hour_ago());
    await tap(c, m.status_sessions_title());
    await tap(c, m.status_table_filter());
    await tap(c, m.status_table_without_terminal());
    await tap(c, m.status_table_sort());
    await tap(c, m.status_table_sort_age());
    await tap(c, m.status_tab_overview());
    expect(c.textContent).toContain(m.status_axis_hour_ago());
    await tap(c, m.status_sessions_title());
    expect(button(c, m.status_table_filter())?.textContent).toContain(m.status_table_without_terminal());
    expect(button(c, m.status_table_sort())?.textContent).toContain(m.status_table_sort_age());
    await tap(c, 'Notebook');
    expect(button(c, m.status_table_filter())?.textContent).toContain(m.status_table_all());
    expect(button(c, m.status_table_sort())?.textContent).toContain(m.status_server_cpu());
  });

  it('histórico parcial ocupa apenas o intervalo medido e deixa falhas em branco', async () => {
    const at = Date.parse(FIXTURE.generated_at);
    const history = [615, 600, 30, 15].map((seconds) => ({
      ts: new Date(at - seconds * 1000).toISOString(), hangar: 1, agents: 2, rest: 3,
    }));
    calls.getStatus.mockResolvedValue({ ...FIXTURE, pc: { ...FIXTURE.pc!, cpu_history: history } });
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    const coverage = () => {
      const chart = c.querySelector('[role="image"] polygon[points]')!.closest('svg')!;
      const width = Number(chart.getAttribute('width'));
      return [...chart.querySelectorAll('polygon')].map((polygon) => {
        const positions = polygon.getAttribute('points')!.split(' ').map((p) => Number(p.split(',')[0]) / width);
        return [Math.min(...positions), Math.max(...positions)];
      });
    };
    expect(coverage().some(([start, end]) => Math.abs(start - 0.9) < 0.0001 && Math.abs(end - 0.95) < 0.0001)).toBe(true);
    await tap(c, m.status_cpu_1h());
    const hour = coverage();
    expect(hour.some(([x]) => Math.abs(x - 0.82917) < 0.0001)).toBe(true);
    expect(hour.some(([, x]) => Math.abs(x - 0.99583) < 0.0001)).toBe(true);
    expect(hour.every(([start, end]) => end - start < 0.005)).toBe(true);
  });

  it('releitura descarta o SSE antigo e se recupera se a nova conexão falhar', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    const first = fakeSource();
    const recovered = fakeSource();
    const next = { ...FIXTURE, host: { ...FIXTURE.host!, cpus: 16 }, generated_at: '2026-11-17T14:24:00Z' };
    calls.getStatus.mockResolvedValueOnce(FIXTURE).mockResolvedValueOnce(next).mockResolvedValue({
      ...FIXTURE, generated_at: '2026-11-17T14:00:00Z', server: { ...FIXTURE.server!, started_at: '2026-11-17T13:59:00Z' },
    });
    calls.openStream.mockReturnValueOnce(first).mockImplementationOnce(() => { throw new Error('disconnected'); }).mockReturnValue(recovered);
    const c = await mount();
    await tap(c, m.status_refresh());
    await act(async () => first.emit('status', JSON.stringify(FIXTURE)));
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '16' }));
    expect(c.textContent).toContain(m.status_error_title());
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(c.textContent).not.toContain(m.status_error_title());
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '8' }));
    await act(async () => recovered.emit('status', JSON.stringify({ ...next, generated_at: 'invalid' })));
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '16' }));
    expect(button(c, m.status_refresh())?.textContent).toContain(m.status_refresh());
  });

  it('atualização conserva a leitura válida e mostra falha até a próxima leitura', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    let reject!: (error: Error) => void;
    calls.getStatus.mockResolvedValueOnce(FIXTURE)
      .mockReturnValueOnce(new Promise((_, fail) => { reject = fail; }))
      .mockResolvedValue({ ...FIXTURE, host: { ...FIXTURE.host!, cpus: 32 }, generated_at: new Date(Date.now() + 4000).toISOString() });
    calls.openStream.mockImplementation(() => fakeSource());
    const c = await mount();
    const refresh = () => button(c, m.status_refresh());
    expect(refresh()).not.toBeNull();
    expect(refresh()?.textContent).toContain(m.status_updated_now());
    await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
    expect(refresh()?.textContent).toContain(m.status_updated_ago({ time: m.status_updated_seconds({ n: '3' }) }));
    await tap(c, m.status_refresh());
    expect(refresh()?.disabled).toBe(true);
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '8' }));
    await act(async () => reject(new Error('offline')));
    expect(c.textContent).toContain(m.status_error_title());
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '8' }));
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(c.textContent).not.toContain(m.status_error_title());
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '32' }));
    expect(refresh()?.textContent).toContain(m.status_updated_now());
  });

  it.each(['sucesso', 'falha'])('atualização manual no resumo aguarda a leitura automática do outro servidor (%s)', async (outcome) => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b];
    calls.byServer = [{ server: a, error: null }, { server: b, error: null }];
    calls.openStream.mockReturnValue(fakeSource());
    let finish!: () => void;
    const remote = { ...FIXTURE, attention: [], host: { ...FIXTURE.host!, cpus: 16 } };
    const note = vi.fn().mockResolvedValueOnce(remote)
      .mockImplementationOnce(() => new Promise((resolve, reject) => {
        finish = () => outcome === 'sucesso' ? resolve(remote) : reject(new Error('offline'));
      }))
      .mockRejectedValueOnce(new Error('unavailable'));
    calls.getStatus.mockImplementation((server: Server) => server.id === 'b' ? note() : Promise.resolve(FIXTURE));
    const c = await mount(createElement(HealthIcon));
    await tap(c, m.status_icon_label());
    await tap(c, 'Notebook');
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    await tap(c, m.status_refresh());
    expect(note).toHaveBeenCalledTimes(2);
    expect(button(c, m.status_refresh())?.disabled).toBe(true);
    await act(async () => finish());
    expect(note).toHaveBeenCalledTimes(3);
    expect(c.textContent).toContain(m.status_error_title());
    expect(button(c, m.status_refresh())?.disabled).toBe(false);
  });

  it('só avisa sobre a falha de outro servidor com leitura válida se a atualização foi pedida', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b];
    calls.byServer = [{ server: a, error: null }, { server: b, error: null }];
    calls.openStream.mockReturnValue(fakeSource());
    const remote = { ...FIXTURE, attention: [], host: { ...FIXTURE.host!, cpus: 16 } };
    let fail = false;
    calls.getStatus.mockImplementation((server: Server) => {
      if (server.id === 'a') return Promise.resolve(FIXTURE);
      return fail ? Promise.reject(new Error('offline')) : Promise.resolve(remote);
    });
    const c = await mount(createElement(HealthIcon));
    await tap(c, m.status_icon_label());
    await tap(c, 'Notebook');
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '16' }));
    fail = true;
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(c.textContent).not.toContain(m.status_error_title());
    await tap(c, m.status_refresh());
    expect(c.textContent).toContain(m.status_error_title());
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '16' }));
  });

  it.each(['botão', 'Android'])('volta aos avisos antes de sair para Diagnóstico (%s)', async (trigger) => {
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    const back = async () => {
      if (trigger === 'Android') await act(async () => { expect(calls.hardwareBack?.()).toBe(true); });
      else await tap(c, m.native_settings_back());
    };
    await tap(c, m.status_tab_diagnostics());
    await tap(c, m.status_health_attention({ count: '5' }));
    const alerts = c.querySelector<HTMLElement>('[data-start]')!;
    await act(async () => {
      alerts.scrollTop = 88;
      alerts.dispatchEvent(new Event('scroll'));
    });
    const disk = m.status_attention_disk_full({ pct: '76' });
    await tap(c, disk);
    expect(c.textContent).toContain(m.status_host_disk_use());
    await back();
    expect(button(c, disk)).not.toBeNull();
    expect(c.querySelector<HTMLElement>('[data-start]')!.dataset.start).toBe('88');
    await tap(c, m.status_attention_session_dead({ name: 'hangar-3' }));
    expect(c.textContent).toContain(m.status_sessions_dead_one({ name: 'hangar-3' }));
    await back();
    expect(button(c, disk)).not.toBeNull();
    await back();
    expect(c.textContent).toContain(m.status_days_title());
    expect(calls.hardwareBack).toBeUndefined();
  });

  it('restaura a rolagem apenas ao montar a página e não ao receber o SSE', async () => {
    const source = fakeSource();
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockReturnValue(source);
    const c = await mount();
    const pane = () => c.querySelector<HTMLElement>('[data-start]')!;
    const first = pane();
    expect(first.dataset.start).toBe('0');
    await act(async () => {
      first.scrollTop = 200;
      first.dispatchEvent(new Event('scroll'));
    });
    await act(async () => source.emit('status', JSON.stringify({ ...FIXTURE, attention: [] })));
    expect(pane()).toBe(first);
    expect(pane().dataset.start).toBe('0');
    await tap(c, m.status_memory_title());
    expect(pane().dataset.start).toBe('0');
    await tap(c, m.native_settings_back());
    expect(pane().dataset.start).toBe('200');
  });

  it('abas e detalhes mantêm a máquina, o destino do aviso e o retorno', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b, vps];
    calls.byServer = [{ server: a, error: null }, { server: b, error: null }, { server: vps, error: 'offline' }];
    const source = fakeSource();
    const noteSnap = { ...FIXTURE, attention: [], host: { ...FIXTURE.host!, cpus: 16 } };
    calls.getStatus.mockImplementation((server: Server) => Promise.resolve(server.id === 'b' ? noteSnap : FIXTURE));
    calls.openStream.mockReturnValue(source);
    const c = await mount();
    expect(button(c, m.status_tab_overview())).not.toBeNull();
    expect(c.textContent).toContain(m.status_cpu_groups());
    expect(c.textContent).not.toContain(m.status_days_title());
    const hourAxis = () => [...c.querySelectorAll('span')].some((el) => el.textContent === m.status_axis_hour_ago());
    await tap(c, m.status_cpu_1h());
    expect(hourAxis()).toBe(true);
    await tap(c, m.status_cpu_5min());
    expect(hourAxis()).toBe(false);
    await tap(c, m.status_memory_title());
    expect(c.textContent).toContain('chrome');
    await tap(c, m.native_settings_back());
    await tap(c, m.status_health_attention({ count: '5' }));
    await tap(c, m.status_attention_disk_full({ pct: '76' }));
    expect(c.textContent).toContain(m.status_host_disk_use());
    await tap(c, m.native_settings_back());
    expect(button(c, m.status_attention_disk_full({ pct: '76' }))).not.toBeNull();
    await tap(c, m.native_settings_back());
    expect(c.textContent).toContain(m.status_cpu_groups());
    await tap(c, m.status_tab_diagnostics());
    expect(c.textContent).toContain(m.status_days_title());
    await tap(c, m.status_slow_title());
    expect(c.textContent).toContain('GET /api/costs');
    await tap(c, m.native_settings_back());
    expect(c.textContent).toContain(m.status_days_title());
    await tap(c, m.status_sessions_title());
    expect(c.querySelector<HTMLButtonElement>('button[aria-label^="hangar-status, "]')?.disabled).toBe(false);
    await tap(c, 'Notebook');
    expect(button(c, m.status_tab_overview())).not.toBeNull();
    expect(calls.getStatus).toHaveBeenCalledWith(b, FULL);
    expect(c.textContent).toContain('hangar-status');
    // Como o outro PC está conectado direto no app, as sessões dele abrem direto no servidor selecionado.
    const nbSession = c.querySelector<HTMLButtonElement>('button[aria-label^="hangar-status, "]');
    expect(nbSession?.disabled).toBe(false);
    await act(async () => { nbSession!.click(); });
    expect(calls.push).toHaveBeenCalledWith('/s/b/hangar-status');
    await tap(c, m.status_tab_overview());
    expect(c.textContent).toContain(m.status_host_hint_cpus({ cpus: '16' }));
    await tap(c, m.mobile_status_machine_unreachable({ name: 'VPS' }));
    expect(c.textContent).toContain(m.status_down_title({ server: 'VPS' }));
    expect(c.textContent).not.toContain(m.status_host_hint_cpus({ cpus: '16' }));
  });

  it('tablet com ícone e tela montados mantém a leitura de B no ícone quando a tela seleciona B', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    calls.servers = [a, b];
    calls.byServer = [{ server: a, error: null }, { server: b, error: null }];
    calls.openStream.mockImplementation(() => fakeSource());
    calls.getStatus.mockImplementation((server: Server) =>
      Promise.resolve(server.id === 'b' ? { ...FIXTURE, attention: [] } : FIXTURE),
    );
    const c = await mount(createElement('div', null, createElement(HealthIcon), createElement(StatusScreen)));
    const iconReadsOfB = () => calls.getStatus.mock.calls.filter(([s, opts]) => s.id === 'b' && opts?.icon === true).length;
    expect(iconReadsOfB()).toBe(1);
    await tap(c, 'Notebook');
    await act(async () => { await vi.advanceTimersByTimeAsync(25_000); });
    expect(iconReadsOfB()).toBeGreaterThanOrEqual(2);
  });

  it('cartões de máquinas associam pela identidade estável e não por rótulo duplicado', async () => {
    const dupA: Server = { ...a, label: 'Notebook' };
    const dupB: Server = { ...b, label: 'Notebook' };
    calls.servers = [dupA, dupB];
    calls.byServer = [{ server: dupA, error: null }, { server: dupB, error: null }];
    calls.openStream.mockImplementation(() => fakeSource());
    const snapA: StatusSnapshot = {
      ...FIXTURE,
      machines: [
        { id: 'pc-a', label: 'Notebook', this_machine: true, state: 'ok', server_version: '0.1.0', outdated: false, lan: false },
        { id: 'pc-b', label: 'Notebook', this_machine: false, state: 'ok', server_version: '0.1.0', outdated: false, lan: false },
        { id: 'pc-c', label: 'Notebook', this_machine: false, state: 'ok', server_version: '0.1.0', outdated: false, lan: false },
      ],
    };
    const snapB: StatusSnapshot = {
      ...FIXTURE,
      machines: [{ id: 'pc-b', label: 'Notebook', this_machine: true, state: 'ok', server_version: '0.1.0', outdated: false, lan: false }],
    };
    calls.getStatus.mockImplementation((server: Server) => Promise.resolve(server.id === 'b' ? snapB : snapA));
    const c = await mount();
    await tap(c, m.status_machines_title());
    const buttons = [...c.querySelectorAll<HTMLButtonElement>('button')].filter((el) => el.textContent?.includes('0.1.0'));
    expect(buttons.length).toBe(2);
    await act(async () => { buttons[1].click(); });
    expect(calls.setParams).toHaveBeenLastCalledWith({ machine: 'b', jump: undefined });
  });

  it('sucesso: desenha os blocos da fixture, a lista de atenção e segue o SSE', async () => {
    const source = fakeSource();
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockReturnValue(source);
    const c = await mount();
    const text = c.textContent ?? '';
    expect(calls.getStatus).toHaveBeenCalledWith(a, FULL);
    expect(calls.openStream).toHaveBeenCalledTimes(1);
    expect(calls.openStream).toHaveBeenCalledWith(a, undefined, FULL);
    expect(text).toContain(m.status_health_attention({ count: '5' }));
    expect(text).toContain(m.status_cpu_groups());
    await tap(c, m.status_health_attention({ count: '5' }));
    expect(button(c, m.status_attention_disk_full({ pct: '76' }))).not.toBeNull();
    await tap(c, m.status_attention_machine_outdated({ name: 'Casa', version: '0.1.0.10790' }));
    expect(c.textContent).toContain('DELPHI-02');
    expect(c.textContent).toContain(m.status_machines_outdated());
    await tap(c, m.status_sessions_title());
    expect(c.textContent).toContain(m.status_sessions_dead_one({ name: 'hangar-3' }));
    await tap(c, m.status_tab_diagnostics());
    expect(c.textContent).toContain(m.status_update_available({ version: '0.1.0.10833' }));
    await tap(c, m.status_outside_title());
    expect(c.textContent).toContain(m.status_leftover_tmux({ count: '2', names: 'cx-antigo, teste-voz' }));
    await tap(c, m.status_tab_overview());
    await tap(c, m.status_parts_title());
    expect(c.textContent).toContain(m.status_part_server());
    await tap(c, m.native_settings_back());
    await act(async () => source.emit('status', JSON.stringify({ ...FIXTURE, attention: [] })));
    expect(c.textContent).toContain(m.status_health_ok());
  });

  it('vazio: sem pontos de atenção, sem sessões e só esta máquina', async () => {
    calls.getStatus.mockResolvedValue({
      ...FIXTURE,
      attention: [],
      exits: { items: [] },
      machines: FIXTURE.machines!.filter((x) => x.this_machine),
      sessions: { open: 0, by_provider: [], by_process: [], dead: [], asleep: 0, queued: 0 },
    } satisfies StatusSnapshot);
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    expect(c.textContent).toContain(m.status_health_ok());
    await tap(c, m.status_tab_diagnostics());
    expect(c.textContent).toContain(m.status_days_none());
    await tap(c, m.status_machines_title());
    expect(c.textContent).toContain(m.status_machines_only_this());
    await tap(c, m.status_sessions_title());
    expect(c.textContent).toContain(m.status_sessions_none());
  });

  it('Connect ligando: a linha do passo e, no download, a barra com os MB', async () => {
    const MIB = 1024 * 1024;
    const stage = { step: 'downloading_caddy', done_bytes: 12 * MIB, total_bytes: 40 * MIB };
    calls.params = { jump: 'outside' };
    calls.getStatus.mockResolvedValue({ ...FIXTURE, outside: { connect: { enabled: true, running: false, stage } } } satisfies StatusSnapshot);
    const source = fakeSource();
    calls.openStream.mockReturnValue(source);
    const c = await mount();
    const mb = new Intl.NumberFormat(intlLocale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 });
    expect(c.textContent).toContain(m.connect_step_now({ step: m.connect_step_downloading_caddy() }));
    const progress = m.connect_download_progress({ done: mb.format(12), total: mb.format(40) });
    expect(c.textContent).toContain(progress);
    expect([...c.querySelectorAll('[role="progressbar"]')].map((e) => e.getAttribute('aria-valuetext'))).toEqual([progress]);

    const next = { ...FIXTURE, outside: { connect: { enabled: true, running: false, stage: { step: 'certificate' } } } };
    await act(async () => source.emit('status', JSON.stringify(next)));
    expect(c.textContent).toContain(m.connect_step_now({ step: m.connect_step_certificate() }));
    expect(c.querySelector('[role="progressbar"]')).toBeNull();
  });

  it('Connect que parou: o erro traduzido e o passo em que parou, vindo do servidor', async () => {
    const stage = { step: 'failed', code: 'connect_tunnel_down', at: 'certificate' };
    calls.params = { jump: 'outside' };
    calls.getStatus.mockResolvedValue({ ...FIXTURE, outside: { connect: { enabled: true, running: false, error: 'caiu', stage } } } satisfies StatusSnapshot);
    calls.openStream.mockReturnValue(fakeSource());
    const text = (await mount()).textContent ?? '';
    expect(text).toContain(m.status_connect_failed());
    expect(text).toContain(m.connect_failed_tunnel_down());
    expect(text).toContain(m.connect_failed_at({ step: m.connect_step_certificate() }));
    expect(text).not.toContain(m.connect_retry());
  });

  it('Connect que parou na conferência de fora com os dois processos de pé: o cartão diz falha, não ligado', async () => {
    const stage = { step: 'failed', code: 'connect_outside_unreachable', at: 'checking_outside' };
    calls.params = { jump: 'outside' };
    calls.getStatus.mockResolvedValue({ ...FIXTURE, outside: { connect: { enabled: true, running: true, stage } } } satisfies StatusSnapshot);
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    const tile = (value: string) => c.querySelector(`[aria-label="${m.status_outside_connect()}: ${value}"]`);
    expect(tile(m.status_connect_failed())).not.toBeNull();
    expect(tile(m.status_on())).toBeNull();
    const failure = [...c.querySelectorAll('[accessibilityliveregion]')].find((e) => e.textContent === m.connect_failed_outside());
    expect(failure?.getAttribute('accessibilityliveregion')).toBe('polite');
  });

  it('passo da ligação é anunciado pelo leitor de tela quando muda', async () => {
    calls.params = { jump: 'outside' };
    calls.getStatus.mockResolvedValue({ ...FIXTURE, outside: { connect: { enabled: true, running: false, stage: { step: 'certificate' } } } } satisfies StatusSnapshot);
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    const line = [...c.querySelectorAll('[accessibilityliveregion]')].find((e) => e.textContent === m.connect_step_now({ step: m.connect_step_certificate() }));
    expect(line?.getAttribute('accessibilityliveregion')).toBe('polite');
  });

  it('Connect que parou num servidor sem o passo: só o erro, sem "parou em"', async () => {
    const stage = { step: 'failed', code: 'connect_tunnel_down' };
    calls.params = { jump: 'outside' };
    calls.getStatus.mockResolvedValue({ ...FIXTURE, outside: { connect: { enabled: true, running: false, error: 'caiu', stage } } } satisfies StatusSnapshot);
    calls.openStream.mockReturnValue(fakeSource());
    const text = (await mount()).textContent ?? '';
    expect(text).toContain(m.connect_failed_tunnel_down());
    expect(text).not.toContain(m.connect_failed_at({ step: '' }).trim());
  });

  it('sem máquina cadastrada: o aviso de vazio e nenhum pedido', async () => {
    calls.servers = [];
    calls.activeId = null;
    calls.byServer = [];
    expect((await mount()).textContent).toContain(m.maquinas_vazio());
    expect(calls.getStatus).not.toHaveBeenCalled();
  });

  it('erro: diz o código e tenta de novo; sem SSE enquanto não leu', async () => {
    calls.getStatus.mockRejectedValue(Object.assign(new Error('500: boom'), { status: 500 }));
    const c = await mount();
    expect(c.textContent).toContain(m.status_error_title());
    expect(c.textContent).toContain(m.status_error_http({ server: 'Casa', code: '500' }));
    expect(calls.openStream).not.toHaveBeenCalled();
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockReturnValue(fakeSource());
    await act(async () => button(c, m.status_retry())!.click());
    expect(calls.getStatus).toHaveBeenCalledTimes(2);
    expect(c.textContent).toContain(m.status_cpu_groups());
  });

  it('parado: só informa e manda abrir o computador; nada sai do aparelho', async () => {
    const fixedNow = Date.parse('2026-06-15T12:00:00Z');
    vi.useFakeTimers();
    vi.setSystemTime(fixedNow);
    calls.byServer = [{ server: a, error: 'offline', offlineSince: fixedNow - 120_000 }];
    const c = await mount();
    expect(c.textContent).toContain(m.status_down_title({ server: 'Casa' }));
    expect(c.textContent).toContain(m.status_down_since({ time: m.status_duration_minutes({ n: '2' }) }));
    expect(calls.getStatus).not.toHaveBeenCalled();
    expect(calls.openStream).not.toHaveBeenCalled();
    expect([...c.querySelectorAll('button')].map((b) => b.getAttribute('aria-label'))).toEqual([m.status_retry()]);
    await act(async () => button(c, m.status_retry())!.click());
    expect(calls.reconnect).toHaveBeenCalledOnce();
  });

  it('servidor estacionado: nenhum SSE nem leitura', async () => {
    calls.parked.mockReturnValue(true);
    const c = await mount();
    expect(c.textContent).toContain(m.status_down_title({ server: 'Casa' }));
    expect(calls.getStatus).not.toHaveBeenCalled();
    expect(calls.openStream).not.toHaveBeenCalled();
  });

  it('endereço que não provou a identidade: frase própria, não "HTTP 409"', async () => {
    calls.getStatus.mockRejectedValue(Object.assign(new Error(m.mobile_machines_identity_unconfirmed()), { status: 409, code: 'server_identity_unconfirmed' }));
    const c = await mount();
    expect(c.textContent).toContain(m.mobile_machines_identity_unconfirmed());
    expect(c.textContent).not.toContain(m.status_error_http({ server: 'Casa', code: '409' }));
  });

  it('marcadores do mesmo dia que se sobrepõem viram um alvo que abre a lista do dia', async () => {
    const fixedNow = Date.parse('2026-06-15T15:00:00Z');
    vi.useFakeTimers();
    vi.setSystemTime(fixedNow);
    const day = new Date(fixedNow); day.setHours(12, 0, 0, 0);
    const base = day.getTime() - 86_400_000;
    const crash = (ms: number, cause: string) => ({ ts: new Date(ms).toISOString(), kind: 'crash' as const, cause, error_lines: [] });
    calls.getStatus.mockResolvedValue({ ...FIXTURE, generated_at: new Date(fixedNow).toISOString(), exits: { items: [crash(base, 'out_of_memory'), crash(base + 600_000, 'watchdog')] } });
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    await tap(c, m.status_tab_diagnostics());
    const marks = [...c.querySelectorAll<HTMLButtonElement>('button[aria-label]')]
      .filter((b) => b.getAttribute('aria-label')!.startsWith(`${m.status_exit_crash()} · `));
    expect(marks).toHaveLength(1);
    expect(marks[0].textContent).toBe('2');
    await act(async () => marks[0].click());
    expect(c.textContent).toContain(m.status_exit_cause_out_of_memory());
    expect(c.textContent).toContain(m.status_exit_cause_watchdog());
  });

  it('a saída escolhida segue a mesma quando o retrato seguinte muda a lista', async () => {
    const fixedNow = Date.parse('2026-06-15T15:00:00Z');
    vi.useFakeTimers();
    vi.setSystemTime(fixedNow);
    const day = new Date(fixedNow); day.setHours(12, 0, 0, 0);
    const ago = (n: number) => new Date(day.getTime() - n * 86_400_000).toISOString();
    const oom = { ts: ago(1), kind: 'crash' as const, cause: 'out_of_memory', error_lines: [] };
    const upd = (n: number) => ({ ts: ago(n), kind: 'update' as const, from: 'a', to: 'b', error_lines: [] });
    const source = fakeSource();
    const now = new Date(fixedNow).toISOString();
    calls.getStatus.mockResolvedValue({ ...FIXTURE, generated_at: now, exits: { items: [upd(3), oom] } });
    calls.openStream.mockReturnValue(source);
    const c = await mount();
    await tap(c, m.status_tab_diagnostics());
    const mark = c.querySelector<HTMLButtonElement>(`button[aria-label^="${m.status_exit_crash()} · "]`)!;
    await act(async () => mark.click());
    expect(c.textContent).toContain(m.status_exit_cause_out_of_memory());
    await act(async () => source.emit('status', JSON.stringify({ ...FIXTURE, generated_at: now, exits: { items: [upd(5), upd(3), oom] } })));
    expect(c.textContent).toContain(m.status_exit_cause_out_of_memory());
    expect(c.textContent).not.toContain(m.status_exit_versions({ from: 'a', to: 'b' }));
  });

  it('curva e colunas: controle ajustável que diz o valor, e o ponto escolhido segue o minuto', async () => {
    const source = fakeSource();
    calls.getStatus.mockResolvedValue(OLD);
    calls.openStream.mockReturnValue(source);
    const c = await mount();
    const series = FIXTURE.server!.rss_series;
    const lastV = series[series.length - 1].v;
    const curve = () => c.querySelector<HTMLElement>(`[role="adjustable"][aria-label^="${m.status_server_memory()},"]`)!;
    expect(curve().getAttribute('aria-valuetext')).toBe(m.status_point_ago({ value: bytes(lastV), n: '0' }));
    await act(async () => curve().click());
    expect(c.textContent).toContain(m.status_point_ago({ value: bytes(lastV), n: '0' }));
    // Um minuto depois a série anda: o ponto escolhido é o mesmo, agora "há 1 min".
    const next = [...series.slice(1), { ts: '2026-11-17T14:24:00Z', v: lastV * 2 }];
    await act(async () => source.emit('status', JSON.stringify({ ...OLD, server: { ...FIXTURE.server!, rss_series: next } })));
    expect(c.textContent).toContain(m.status_point_ago({ value: bytes(lastV), n: '1' }));

    await tap(c, m.status_tab_diagnostics());
    await tap(c, m.status_slow_title());
    const hours = FIXTURE.slow!.hours;
    const lastHour = hours[hours.length - 1];
    const columns = c.querySelector<HTMLElement>(`[role="adjustable"][aria-label="${m.status_slow_chart()}"]`)!;
    expect(columns.getAttribute('aria-valuetext')).toBe(m.status_slow_hour({
      hour: `${String(new Date(lastHour.hour_start).getHours()).padStart(2, '0')}h`, slow: String(lastHour.slow), errors: String(lastHour.errors) }));
  });

  it('a janela de 7 dias vira com o retrato do dia seguinte, mesmo com as saídas iguais', async () => {
    const label = (iso: string) => {
      const d = new Date(dayStartOf(iso));
      return `${d.toLocaleDateString(intlLocale(), { weekday: 'short' }).replace(/\.$/, '')} ${d.getDate()}`;
    };
    const source = fakeSource();
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockReturnValue(source);
    const c = await mount();
    await tap(c, m.status_tab_diagnostics());
    const oldest = new Date(dayStartOf(FIXTURE.generated_at) - 6 * 86_400_000).toISOString();
    const tomorrow = new Date(Date.parse(FIXTURE.generated_at) + 86_400_000).toISOString();
    expect(c.textContent).toContain(label(oldest));
    expect(c.textContent).not.toContain(label(tomorrow));
    await act(async () => source.emit('status', JSON.stringify({ ...FIXTURE, generated_at: tomorrow })));
    expect(c.textContent).not.toContain(label(oldest));
    expect(c.textContent).toContain(label(tomorrow));
  });

  it('servidor recriado com os mesmos dados não reabre o SSE; token novo reabre', async () => {
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockImplementation(() => fakeSource());
    const root = createRoot(document.createElement('div'));
    roots.add(root);
    const render = () => act(async () => root.render(createElement(StatusScreen)));
    await render();
    expect(calls.openStream).toHaveBeenCalledTimes(1);
    calls.servers = [{ ...a }];
    await render();
    expect(calls.getStatus).toHaveBeenCalledTimes(1);
    expect(calls.openStream).toHaveBeenCalledTimes(1);
    const renewed = { ...a, token: 'tb' };
    calls.servers = [renewed];
    await render();
    expect(calls.openStream).toHaveBeenCalledTimes(2);
    expect(calls.openStream).toHaveBeenLastCalledWith(renewed, undefined, FULL);
  });

  it('token novo não mostra o retrato lido com o anterior até a primeira leitura dele', async () => {
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockImplementation(() => fakeSource());
    const container = document.createElement('div');
    const root = createRoot(container);
    roots.add(root);
    const render = () => act(async () => root.render(createElement(StatusScreen)));
    await render();
    expect(container.textContent).toContain(m.status_cpu_groups());
    calls.servers = [{ ...a, label: 'Outro nome' }];
    await render();
    expect(container.textContent, 'só o rótulo mudou: o retrato fica').toContain(m.status_cpu_groups());
    calls.servers = [{ ...a, token: 'tb' }];
    calls.getStatus.mockReturnValue(new Promise(() => {}));
    await render();
    expect(container.textContent).not.toContain(m.status_cpu_groups());
    expect(container.textContent, 'carregando, sem erro').not.toContain(m.status_error_title());
  });

  it('retrato igual bloco a bloco mantém a referência do bloco', () => {
    const next: StatusSnapshot = { ...JSON.parse(JSON.stringify(FIXTURE)), generated_at: 'depois', sessions: { ...FIXTURE.sessions!, queued: 99 } };
    const out = keepUnchanged(FIXTURE, next);
    expect(out.host).toBe(FIXTURE.host);
    expect(out.attention).toBe(FIXTURE.attention);
    expect(out.sessions).toBe(next.sessions);
    expect(out.generated_at).toBe('depois');
  });

  it('a semana da linha são sete dias de calendário, inclusive na troca de horário', () => {
    const tz = process.env.TZ;
    process.env.TZ = 'America/New_York';
    try {
      // O horário de verão de Nova York acaba em 1/11/2026: aquele dia tem 25 h.
      const bounds = weekBounds(new Date(2026, 10, 4).getTime());
      expect(bounds.map((b) => new Date(b).getDate())).toEqual([29, 30, 31, 1, 2, 3, 4, 5]);
      expect(bounds.every((b) => new Date(b).getHours() === 0)).toBe(true);
      expect(dayIndex(bounds, new Date(2026, 10, 1, 23, 30).getTime())).toBe(3);
      expect(dayIndex(bounds, bounds[0] - 1)).toBe(-1);
      expect(dayIndex(bounds, bounds[7])).toBe(-1);
    } finally {
      if (tz === undefined) delete process.env.TZ;
      else process.env.TZ = tz;
    }
  });

  it('a saída anterior à primeira meia-noite fica fora da linha e da contagem', async () => {
    const source = fakeSource();
    const before = new Date(dayStartOf(FIXTURE.generated_at) - 6 * 86_400_000 - 3_600_000).toISOString();
    calls.getStatus.mockResolvedValue({ ...FIXTURE, exits: { items: [{ ts: before, kind: 'crash', error_lines: [] }] } });
    calls.openStream.mockReturnValue(source);
    const c = await mount();
    await tap(c, m.status_tab_diagnostics());
    expect(c.textContent).toContain(m.status_days_none());
  });

  it('o "há N min" da curva sai do horário dos pontos, não da posição', () => {
    const points = [{ ts: '2026-11-17T14:00:00Z', v: 1 }, { ts: '2026-11-17T14:05:00Z', v: 2 }, { ts: '2026-11-17T14:06:00Z', v: 3 }];
    expect(minutesBefore(points, 0, 2)).toBe(6);
    expect(minutesBefore(points, 2, 2)).toBe(0);
  });

  it('servidor antigo: sem faixas nem lista, ficam a barra por provedor e os blocos de antes', async () => {
    calls.getStatus.mockResolvedValue(OLD);
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    expect(c.textContent).not.toContain(m.status_cpu_groups());
    expect(c.textContent).not.toContain(m.status_memory_title());
    await tap(c, m.status_tab_diagnostics());
    expect(c.textContent).toContain(m.status_days_title());
    await tap(c, m.status_sessions_title());
    // Fatia grande (Claude, ~62%) leva o valor dentro; a pequena (Pi, ~5%) fica sem rótulo.
    const bar = () => c.querySelector<HTMLElement>(`[role="image"][aria-label^="${m.status_sessions_title()}:"]`)!;
    const providers = FIXTURE.sessions!.by_provider;
    expect(bar().getAttribute('aria-label')).toContain('Codex');
    expect(bar().children[0].textContent).toBe(bytes(providers[0].rss_bytes));
    expect(providers[2].key).toBe('pi');
    expect(bar().children[2].textContent).toBe('');
    await act(async () => button(c, m.status_sessions_by_process())!.click());
    expect(bar().getAttribute('aria-label')).toContain(m.status_process_codex_app_server());
  });

  it('tabela de sessões: CPU decrescente, filtro por tipo e o toque abre a conversa', async () => {
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    await tap(c, m.status_sessions_title());
    const rows = () => [...c.querySelectorAll<HTMLButtonElement>('button[aria-label]')]
      .map((b) => b.getAttribute('aria-label')!).filter((l) => FIXTURE.sessions!.items!.some((s) => l.startsWith(`${s.name}, `)))
      .map((l) => l.split(',')[0]);
    // 3,2 > 0,4 = 0,4 (ordem estável) > dormindo sem leitura, por último.
    expect(rows()).toEqual(['hangar-status', 'cx-revisao', 'pi-notas', 'antiga']);
    await tap(c, m.status_table_filter());
    await tap(c, m.status_table_without_terminal());
    expect(rows()).toEqual(['cx-revisao', 'antiga']);
    expect(c.textContent).toContain(m.status_count_of({ shown: '2', total: '4' }));
    await tap(c, m.status_table_sort());
    await tap(c, m.status_server_memory());
    expect(rows()).toEqual(['cx-revisao', 'antiga']);
    await tap(c, m.status_table_filter());
    await tap(c, m.status_table_all());
    expect(rows()).toEqual(['hangar-status', 'cx-revisao', 'pi-notas', 'antiga']);
    await tap(c, m.status_table_sort());
    await tap(c, m.status_table_sort_age());
    expect(rows()).toEqual(['antiga', 'pi-notas', 'hangar-status', 'cx-revisao']);
    const row = c.querySelector<HTMLButtonElement>('button[aria-label^="pi-notas, "]')!;
    await act(async () => row.click());
    expect(calls.push).toHaveBeenCalledWith('/s/a/pi-notas');
  });

  it('faixas: frações da memória total e da CPU da máquina, no corte do nativo; sem faixas, tudo em Resto', () => {
    const host = FIXTURE.host!;
    const pc = FIXTURE.pc!;
    const bands = bandsOf(FIXTURE)!;
    // Bordas em passos de 0,5 %: cada faixa fica a no máximo meio ponto da fração crua.
    [pc.hangar, pc.agents, pc.rest].forEach((s, i) => {
      expect(Math.abs(bands.mem[i] - s.rss_bytes / host.mem_total)).toBeLessThanOrEqual(0.005 + 1e-9);
      expect(Math.abs(bands.cpu[i] - s.cpu_pct! / 100)).toBeLessThanOrEqual(0.005 + 1e-9);
    });
    for (const edge of [bands.mem[0], bands.mem[0] + bands.mem[1]]) expect(Math.abs(edge * 200 - Math.round(edge * 200))).toBeLessThan(1e-6);
    const old = bandsOf(OLD)!;
    expect(old.mem.slice(0, 2)).toEqual([0, 0]);
    expect(old.mem[2]).toBeCloseTo(Math.round(((host.mem_total - host.mem_available) / host.mem_total) * 200) / 200, 9);
    expect(old.cpu.slice(0, 2)).toEqual([0, 0]);
    expect(old.cpu[2]).toBeCloseTo(Math.round(host.cpu_pct! * 2) / 200, 9);
    expect(bandsOf({ ...FIXTURE, host: undefined })).toBeNull();
  });

  it('linhas da tabela: valor ausente vai para o fim em qualquer ordem', () => {
    const items = FIXTURE.sessions!.items!;
    expect(sessionRows(items, 'memory', 'all').map((s) => s.name)).toEqual(['hangar-status', 'cx-revisao', 'pi-notas', 'antiga']);
    expect(sessionRows(items, 'age', 'terminal').map((s) => s.name)).toEqual(['pi-notas', 'hangar-status']);
    expect(sessionRows(items, 'cpu', 'headless').map((s) => s.name)).toEqual(['cx-revisao', 'antiga']);
  });

  it('memória em três grupos: partes do Hangar, sessões e programas de fora com a sobra em "outros"', () => {
    const [hangar, agents, rest] = memoryGroups(FIXTURE)!;
    // Maior primeiro; o servidor (432 MB) vem antes do app (300 MB).
    const sizes = hangar.cells.map((x) => x.bytes);
    expect(sizes).toEqual([...sizes].sort((p, q) => q - p));
    const labels = hangar.cells.map((x) => x.label);
    expect(labels.indexOf(m.status_part_server())).toBeLessThan(labels.indexOf(m.status_part_app()));
    // As três sessões com memória cabem inteiras: sem "+ N sessões"; a sobra dos agentes vira a célula dela.
    expect(agents.cells.slice(0, 3).map((x) => x.label)).toEqual(['hangar-status', 'cx-revisao', 'pi-notas']);
    expect(agents.cells.some((x) => x.label.startsWith('+'))).toBe(false);
    expect(rest.cells.map((x) => x.label)).toEqual(['chrome', 'code', 'slack', m.status_memory_others()]);
    const pc = FIXTURE.pc!;
    expect(rest.cells[3].bytes).toBe(pc.rest.rss_bytes - pc.rest_top.reduce((s, n) => s + n.rss_bytes, 0));
    expect(memoryGroups(OLD)).toBeNull();
  });

  it('retrato com uma sessão nova mantém a referência das linhas que não mudaram', () => {
    const items = FIXTURE.sessions!.items!;
    const next: StatusSnapshot = { ...FIXTURE, sessions: { ...FIXTURE.sessions!, items: [...JSON.parse(JSON.stringify(items.slice(0, 3))), { ...items[3], asleep: false, rss_bytes: 1 }] } };
    const out = keepUnchanged(FIXTURE, next);
    expect(out.sessions!.items![0]).toBe(items[0]);
    expect(out.sessions!.items![2]).toBe(items[2]);
    expect(out.sessions!.items![3]).not.toBe(items[3]);
  });


  it('ícone: número só para problema sério de agora; servidor fora vira "!"', async () => {
    const fixedNow = Date.parse('2026-06-15T12:00:00Z');
    vi.useFakeTimers();
    vi.setSystemTime(fixedNow);
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockReturnValue(fakeSource());
    const container = document.createElement('div');
    const root = createRoot(container);
    roots.add(root);
    await act(async () => root.render(createElement(HealthIcon)));
    const icon = () => container.querySelector<HTMLElement>(`button[aria-label="${m.status_icon_label()}"]`)!;
    // A fixture tem dois "bad": a sessão que caiu conta, a queda que já passou (exits_crash) não.
    expect(icon().getAttribute('aria-valuetext')).toBe(m.status_pop_bad_one());
    expect(icon().textContent).toBe('1');
    calls.byServer = [{ server: a, error: 'offline', offlineSince: fixedNow }];
    await act(async () => root.render(createElement(HealthIcon)));
    expect(icon().getAttribute('aria-valuetext')).toBe(m.status_dot_down());
    expect(icon().textContent).toBe('!');
  });

  it('ícone e tela dividem uma conexão; sem a tela aberta o retrato vem leve', async () => {
    const sources: ReturnType<typeof fakeSource>[] = [];
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockImplementation(() => { const s = fakeSource(); sources.push(s); return s; });
    const root = createRoot(document.createElement('div'));
    roots.add(root);
    const render = (screen: boolean) => act(async () => root.render(createElement('div', null,
      createElement(HealthIcon), screen ? createElement(StatusScreen) : null)));
    await render(false);
    expect(calls.getStatus).toHaveBeenLastCalledWith(a, CLOSED);
    expect(calls.openStream).toHaveBeenCalledTimes(1);
    expect(calls.openStream).toHaveBeenLastCalledWith(a, undefined, CLOSED);
    await render(true);
    expect(sources[0].close).toHaveBeenCalled();
    expect(calls.openStream).toHaveBeenCalledTimes(2);
    expect(calls.openStream).toHaveBeenLastCalledWith(a, undefined, FULL);
    await render(false);
    expect(sources[1].close).toHaveBeenCalled();
    expect(calls.openStream).toHaveBeenCalledTimes(3);
    expect(calls.openStream).toHaveBeenLastCalledWith(a, undefined, CLOSED);
    await act(async () => root.unmount());
    roots.delete(root);
    expect(sources[2].close).toHaveBeenCalled();
  });

  it('o retrato do ícone dá o mesmo número, brilho, anéis e máquinas que o leve', () => {
    const light: StatusSnapshot = { ...FIXTURE, machines: [...FIXTURE.machines!, { ...FIXTURE.machines![1], id: 'app:celular' }] };
    const now = Date.parse(FIXTURE.generated_at);
    const peers = { casa: { snap: FIXTURE, at: now } };
    const seen = (snap: StatusSnapshot) => {
      const items = railItems(snap, peers, now);
      return { bands: bandsOf(snap), ids: peerIds(snap.machines), merged: mergedHealth(healthOf(snap), items, false),
        rail: items?.map((it) => ({ ...it, snap: undefined })) };
    };
    expect(seen(ICON)).toEqual(seen(light));
    expect(seen(ICON).merged.badge).toBe('2');
  });

  it('ícone fechado pede só o dele; o painel aberto pede o leve e carrega até ele chegar, sem blocos vazios', async () => {
    const sources: ReturnType<typeof fakeSource>[] = [];
    const light = Promise.withResolvers<StatusSnapshot>();
    calls.getStatus.mockImplementation((_server: Server, opts: { icon?: boolean }) => (opts.icon ? Promise.resolve(ICON) : light.promise));
    calls.openStream.mockImplementation(() => { const s = fakeSource(); sources.push(s); return s; });
    const c = await mount(createElement(HealthIcon));
    const badge = () => button(c, m.status_icon_label())!.textContent;
    expect(calls.getStatus).toHaveBeenLastCalledWith(a, CLOSED);
    expect(badge()).toBe('1');

    await tap(c, m.status_icon_label());
    expect(calls.getStatus).toHaveBeenLastCalledWith(a, { light: true });
    expect(c.textContent).toContain(m.status_loading());
    expect(c.textContent).not.toContain(m.status_server_memory());
    expect(c.textContent).not.toContain(m.status_one_core_hint());
    expect(badge(), 'o ícone segue com o retrato dele').toBe('1');
    expect(sources[0].close, 'a conexão do ícone segue até a leitura do painel').not.toHaveBeenCalled();

    await act(async () => light.resolve(FIXTURE));
    expect(c.textContent).toContain(m.status_server_memory());
    expect(c.textContent).toContain(m.status_one_core_hint());
    expect(sources[0].close).toHaveBeenCalled();
    expect(calls.openStream).toHaveBeenLastCalledWith(a, undefined, { light: true });

    await tap(c, m.status_icon_label());
    expect(calls.getStatus).toHaveBeenLastCalledWith(a, CLOSED);
    expect(sources[1].close).toHaveBeenCalled();
    expect(calls.openStream).toHaveBeenLastCalledWith(a, undefined, CLOSED);
    expect(badge()).toBe('1');
  });

  it('servidor antigo responde o leve ao ícone: o painel abre já com ele', async () => {
    calls.getStatus.mockImplementation((_server: Server, opts: { icon?: boolean }) => (opts.icon ? Promise.resolve(FIXTURE) : new Promise(() => {})));
    calls.openStream.mockImplementation(() => fakeSource());
    const c = await mount(createElement(HealthIcon));
    expect(button(c, m.status_icon_label())!.textContent).toBe('1');
    await tap(c, m.status_icon_label());
    expect(calls.getStatus).toHaveBeenLastCalledWith(a, { light: true });
    expect(c.textContent).toContain(m.status_server_memory());
    expect(c.textContent).toContain(m.status_one_core_hint());
  });

  describe('troca entre o ícone, o painel e a tela', () => {
    let sources: ReturnType<typeof fakeSource>[];
    beforeEach(() => {
      vi.useFakeTimers();
      vi.setSystemTime(Date.parse(FIXTURE.generated_at));
      sources = [];
      calls.openStream.mockImplementation(() => { const s = fakeSource(); sources.push(s); return s; });
    });
    const tick = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
    const never = () => new Promise<StatusSnapshot>(() => {});
    /** O ícone recebe o dele; o painel e a tela, `rest`. */
    const answer = (rest: () => Promise<StatusSnapshot>) =>
      calls.getStatus.mockImplementation((_server: Server, opts: { icon?: boolean }) => (opts.icon ? Promise.resolve(ICON) : rest()));

    it('reaberto em menos de 30 s, o painel mostra o último leve, que vence na hora dele e não na do quadro do ícone', async () => {
      answer(() => Promise.resolve(FIXTURE));
      const c = await mount(createElement(HealthIcon));
      await tap(c, m.status_icon_label());
      await tap(c, m.status_icon_label());
      await tick(15_000);
      await act(async () => sources.at(-1)!.emit('status', JSON.stringify(ICON)));
      answer(never);
      await tick(5_000);
      await tap(c, m.status_icon_label());
      expect(c.textContent).toContain(m.status_one_core_hint());
      expect(sources.at(-1)!.close, 'com o que mostrar, a do ícone para na hora').toHaveBeenCalled();
      await tick(11_000);
      expect(c.textContent).not.toContain(m.status_one_core_hint());
      expect(c.textContent).toContain(m.status_loading());
      expect(button(c, m.status_icon_label())!.textContent, 'o quadro do ícone ainda vale').toBe('1');
    });

    it('reaberto pelo retrato guardado, o painel já traz o aviso que o ícone recebeu depois', async () => {
      answer(() => Promise.resolve({ ...FIXTURE, attention: [] }));
      const c = await mount(createElement(HealthIcon));
      await tap(c, m.status_icon_label());
      expect(c.textContent).not.toContain(m.status_pop_bad_one());
      await tap(c, m.status_icon_label());
      await act(async () => sources.at(-1)!.emit('status', JSON.stringify(ICON)));
      answer(never);
      await tap(c, m.status_icon_label());
      expect(c.textContent).toContain(m.status_one_core_hint());
      expect(c.textContent).toContain(m.status_pop_bad_one());
    });

    it.each(['painel', 'tela'])('volta do segundo plano (%s): o ícone assina antes e não esvazia o que estava aberto', async (surface) => {
      const listeners = new Set<(state: AppStateStatus) => void>();
      const listen = vi.spyOn(AppState, 'addEventListener').mockImplementation((_type, fn) => {
        listeners.add(fn as (state: AppStateStatus) => void);
        return { remove: () => { listeners.delete(fn as (state: AppStateStatus) => void); } } as ReturnType<typeof AppState.addEventListener>;
      });
      try {
        answer(() => Promise.resolve(FIXTURE));
        // Como no tablet: o ícone da barra fica montado ao lado da tela, e assina primeiro.
        const c = await mount(createElement('div', null, createElement(HealthIcon), surface === 'tela' ? createElement(StatusScreen) : null));
        if (surface === 'painel') await tap(c, m.status_icon_label());
        const content = surface === 'tela' ? m.status_cpu_groups() : m.status_one_core_hint();
        expect(c.textContent).toContain(content);
        const go = (state: AppStateStatus) => act(async () => [...listeners].forEach((fn) => fn(state)));
        await go('background');
        for (const source of sources) expect(source.close).toHaveBeenCalled();
        const opened = sources.length;
        answer(never);
        await tick(10_000);
        await go('active');
        expect(c.textContent).toContain(content);
        expect(calls.getStatus).toHaveBeenLastCalledWith(a, surface === 'tela' ? FULL : { light: true });
        expect(sources, 'a leitura do ícone sem conexão aberta para na troca').toHaveLength(opened);
      } finally {
        listen.mockRestore();
      }
    });

    it('a conexão do ícone que cai já trocada não publica falha nem tenta de novo', async () => {
      const light = Promise.withResolvers<StatusSnapshot>();
      answer(() => light.promise);
      const c = await mount(createElement(HealthIcon));
      await tap(c, m.status_icon_label());
      expect(sources[0].close).not.toHaveBeenCalled();
      await act(async () => sources[0].onerror?.(new Event('error')));
      expect(sources[0].close).toHaveBeenCalled();
      await tick(20_000);
      expect(calls.getStatus, 'só a leitura do ícone e a do painel').toHaveBeenCalledTimes(2);
      expect(c.textContent).toContain(m.status_loading());
      expect(c.textContent).not.toContain(m.status_error_title());
      expect(button(c, m.status_icon_label())!.textContent).toBe('1');
      await act(async () => light.resolve(FIXTURE));
      expect(c.textContent).toContain(m.status_one_core_hint());
      expect(sources).toHaveLength(2);
    });

    it('a leitura do ícone ainda sem conexão aberta para na troca, e a falha dela não aparece', async () => {
      const icon = Promise.withResolvers<StatusSnapshot>();
      const light = Promise.withResolvers<StatusSnapshot>();
      calls.getStatus.mockImplementation((_server: Server, opts: { icon?: boolean }) => (opts.icon ? icon.promise : light.promise));
      const c = await mount(createElement(HealthIcon));
      await tap(c, m.status_icon_label());
      await act(async () => icon.reject(new Error('500: boom')));
      await tick(5_000);
      expect(c.textContent).not.toContain(m.status_error_title());
      expect(calls.getStatus).toHaveBeenCalledTimes(2);
      expect(calls.openStream).not.toHaveBeenCalled();
      await act(async () => light.resolve(FIXTURE));
      expect(c.textContent).toContain(m.status_one_core_hint());
      expect(calls.openStream).toHaveBeenCalledExactlyOnceWith(a, undefined, { light: true });
    });
  });

  describe('dedo encostado no ícone', () => {
    let sources: ReturnType<typeof fakeSource>[];
    beforeEach(() => {
      sources = [];
      calls.getStatus.mockImplementation((_server: Server, opts: { icon?: boolean }) => Promise.resolve(opts.icon ? ICON : FIXTURE));
      calls.openStream.mockImplementation(() => { const s = fakeSource(); sources.push(s); return s; });
    });
    const send = (c: HTMLElement, type: 'mousedown' | 'mouseup') =>
      button(c, m.status_icon_label())!.dispatchEvent(new MouseEvent(type, { bubbles: true }));
    const finger = (c: HTMLElement, type: 'mousedown' | 'mouseup') => act(async () => { send(c, type); });

    it('pede o leve antes de abrir; toque cancelado volta ao do ícone', async () => {
      const c = await mount(createElement(HealthIcon));
      await finger(c, 'mousedown');
      expect(calls.openStream).toHaveBeenCalledTimes(2);
      expect(calls.openStream).toHaveBeenLastCalledWith(a, undefined, { light: true });
      expect(sources[0].close).toHaveBeenCalled();
      expect(c.textContent, 'o painel segue fechado').not.toContain(m.status_server_memory());
      await finger(c, 'mouseup');
      expect(sources[1].close).toHaveBeenCalled();
      expect(calls.openStream).toHaveBeenCalledTimes(3);
      expect(calls.openStream).toHaveBeenLastCalledWith(a, undefined, CLOSED);
      expect(sources[2].close).not.toHaveBeenCalled();
    });

    // No toque curto o React Native solta (`onPressOut`) depois do `onPress`; no longo, antes, no mesmo evento.
    it.each(['curto', 'longo'])('toque %s abre o painel já preenchido, com uma conexão só', async (length) => {
      const c = await mount(createElement(HealthIcon));
      await finger(c, 'mousedown');
      if (length === 'curto') {
        await tap(c, m.status_icon_label());
        await finger(c, 'mouseup');
      } else {
        await act(async () => { send(c, 'mouseup'); button(c, m.status_icon_label())!.click(); });
      }
      expect(c.textContent).toContain(m.status_server_memory());
      expect(c.textContent).not.toContain(m.status_loading());
      expect(calls.getStatus).toHaveBeenCalledTimes(2);
      expect(calls.openStream).toHaveBeenCalledTimes(2);
      expect(sources[1].close).not.toHaveBeenCalled();
    });

    it.each(['coberto', 'desmontado'])('ícone %s no meio do toque solta tudo', async (how) => {
      const c = document.createElement('div');
      const root = createRoot(c);
      roots.add(root);
      const render = (covered: boolean) => act(async () => root.render(createElement(WorkingMarkPaused.Provider, { value: covered }, createElement(HealthIcon))));
      await render(false);
      await finger(c, 'mousedown');
      expect(sources).toHaveLength(2);
      if (how === 'coberto') await render(true);
      else await act(async () => root.render(null));
      expect(sources).toHaveLength(2);
      for (const source of sources) expect(source.close).toHaveBeenCalled();
    });
  });

  it('resumo por máquina mostra o consumo, atualiza a selecionada e abre seus avisos', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at) + 3000);
    const onReload = vi.fn();
    const remote = { ...FIXTURE, attention: FIXTURE.attention.slice(-1), generated_at: new Date(Date.now() - 8000).toISOString() };
    const items = railItems(FIXTURE, { casa: { snap: remote, at: Date.now() } });
    const c = document.createElement('div');
    const root = createRoot(c);
    roots.add(root);
    await act(async () => root.render(createElement(HealthPanel, {
      open: true, anchor: null, view: { kind: 'ok', label: a.label, snap: FIXTURE }, serverId: 'a', items,
      onRetry: vi.fn(), onReload, onClose: vi.fn(),
    })));
    expect(c.textContent).toContain(m.status_one_core_hint());
    expect(c.textContent).toContain(m.status_updated_ago({ time: m.status_updated_seconds({ n: '3' }) }));
    await act(async () => button(c, m.status_group_label())!.click());
    expect(c.textContent).toContain(m.status_usage_hint());
    await act(async () => button(c, 'Casa')!.click());
    expect(c.textContent).toContain(m.status_updated_ago({ time: m.status_updated_seconds({ n: '8' }) }));
    expect(c.textContent).not.toContain(m.status_usage_hint());
    expect(c.querySelector<HTMLButtonElement>('button[aria-label^="hangar-status, "]')?.disabled).toBe(true);
    await act(async () => button(c, m.status_refresh())!.click());
    expect(onReload).toHaveBeenCalledExactlyOnceWith('casa');
    await act(async () => button(c, m.status_pop_soft_one())!.click());
    expect(calls.push).toHaveBeenCalledWith('/config/status?machine=casa&jump=alerts');
  });

  it('painel: sessões abertas contam as dormindo, como no nativo', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    roots.add(root);
    await act(async () => root.render(createElement(HealthPanel, {
      open: true, anchor: null, view: { kind: 'ok', label: 'Casa', snap: FIXTURE }, serverId: 'a', onRetry: () => {}, onClose: () => {},
    })));
    expect(FIXTURE.sessions!.items!.some((s) => s.asleep)).toBe(true);
    expect(container.textContent).toContain(m.status_pop_sessions({ count: String(FIXTURE.sessions!.open) }));
  });

  it('painel com a tela de Status já aberta: "Ver no Status" troca o pedido dela em vez de empilhar outra', async () => {
    calls.pathname = '/config/status';
    const onClose = vi.fn();
    const container = document.createElement('div');
    const root = createRoot(container);
    roots.add(root);
    const render = () => act(async () => root.render(createElement(HealthPanel, {
      open: true, anchor: null, view: { kind: 'ok', label: 'Casa', snap: FIXTURE }, serverId: 'a', onRetry: () => {}, onClose,
    })));
    await render();
    const view = [...container.querySelectorAll<HTMLButtonElement>('button[aria-label]')]
      .find((b) => b.getAttribute('aria-label')!.startsWith(`${m.status_pop_view()}: `))!;
    await act(async () => view.click());
    expect(calls.setParams).toHaveBeenCalledExactlyOnceWith({ jump: 'sessions' });
    expect(calls.push).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledOnce();
    // Noutra tela, o mesmo toque abre o Status no bloco.
    calls.pathname = '/';
    await render();
    await act(async () => view.click());
    expect(calls.push).toHaveBeenCalledExactlyOnceWith('/config/status?jump=sessions');
  });

  it('os valores da tabela das faixas saem do retrato', async () => {
    calls.getStatus.mockResolvedValue(FIXTURE);
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    const text = c.textContent ?? '';
    expect(text).toContain(bytes(FIXTURE.pc!.rest.rss_bytes));
    expect(text).toContain(pct(FIXTURE.pc!.rest.cpu_pct));
    const server = FIXTURE.pc!.hangar_parts.find((p) => p.key === 'server')!;
    await tap(c, m.status_parts_title());
    expect(c.textContent).toContain(m.status_part_cpu({ value: pct(server.cpu_pct) }));
  });

  it('memória total zero: sem faixas, a tela usa os blocos de antes', async () => {
    calls.getStatus.mockResolvedValue({ ...FIXTURE, host: { ...FIXTURE.host!, mem_total: 0, mem_available: 0 } });
    calls.openStream.mockReturnValue(fakeSource());
    const c = await mount();
    expect(c.textContent).not.toContain(m.status_group_label());
    await tap(c, m.status_memory_title());
    expect(c.textContent).toContain('chrome');
    expect(c.textContent).toContain(bytes(FIXTURE.pc!.agents.rss_bytes));
    expect(c.textContent).not.toContain(m.status_memory_hint({ used: bytes(0), total: bytes(0) }));
    await tap(c, m.status_tab_diagnostics());
    expect(c.textContent).toContain(m.status_days_title());
  });

  it('painel na gaveta: abrir o Status, ver um aviso ou uma sessão também fecha a gaveta', async () => {
    const onClose = vi.fn();
    const onNavigate = vi.fn();
    const container = document.createElement('div');
    const root = createRoot(container);
    roots.add(root);
    await act(async () => root.render(createElement(HealthPanel, {
      open: true, anchor: null, view: { kind: 'ok', label: 'Casa', snap: FIXTURE }, serverId: 'a', onRetry: () => {}, onClose, onNavigate,
    })));
    await act(async () => button(container, m.status_pop_open())!.click());
    expect(calls.push).toHaveBeenLastCalledWith('/config/status');
    const view = [...container.querySelectorAll<HTMLButtonElement>('button[aria-label]')]
      .find((b) => b.getAttribute('aria-label')!.startsWith(`${m.status_pop_view()}: `))!;
    await act(async () => view.click());
    await act(async () => container.querySelector<HTMLButtonElement>('button[aria-label^="hangar-status, "]')!.click());
    expect(calls.push).toHaveBeenLastCalledWith('/s/a/hangar-status');
    expect(onClose).toHaveBeenCalledTimes(3);
    expect(onNavigate).toHaveBeenCalledTimes(3);
  });

  it('ao reassinar, mantém a leitura válida sem anunciar ao vivo até a nova resposta', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(Date.parse(FIXTURE.generated_at));
    const next = Promise.withResolvers<StatusSnapshot>();
    calls.getStatus.mockResolvedValueOnce(FIXTURE).mockReturnValueOnce(next.promise);
    calls.openStream.mockImplementation(() => fakeSource());
    const root = createRoot(document.createElement('div'));
    roots.add(root);
    await act(async () => root.render(createElement(StatusScreen)));
    await act(async () => root.render(null));
    const c = await mount();
    expect(c.textContent).toContain(m.status_cpu_groups());
    expect(c.textContent).not.toContain(m.status_pc_live());
    await act(async () => next.resolve(FIXTURE));
    expect(c.textContent).toContain(m.status_pc_live());
  });

  it('a falha da conexão anterior não aparece na seguinte enquanto ela lê', async () => {
    calls.getStatus.mockRejectedValueOnce(Object.assign(new Error('500: boom'), { status: 500 }));
    const container = document.createElement('div');
    const root = createRoot(container);
    roots.add(root);
    const show = (on: boolean) => act(async () => root.render(on ? createElement(StatusScreen) : createElement('div')));
    await show(true);
    expect(container.textContent).toContain(m.status_error_title());
    await show(false);
    calls.getStatus.mockReturnValue(new Promise(() => {}));
    await show(true);
    expect(calls.getStatus).toHaveBeenCalledTimes(2);
    expect(container.textContent).not.toContain(m.status_error_title());
    expect(container.querySelector(`[aria-label="${m.status_loading()}"]`)).not.toBeNull();
  });

  it('retrato guardado há mais de 30 s não volta aceso ao reassinar; dentro do prazo, volta', async () => {
    let t = 1_000_000;
    const now = vi.spyOn(Date, 'now').mockImplementation(() => t);
    try {
      calls.getStatus.mockResolvedValue(FIXTURE);
      calls.openStream.mockReturnValue(fakeSource());
      const container = document.createElement('div');
      const root = createRoot(container);
      roots.add(root);
      const show = (icon: boolean) => act(async () => root.render(icon ? createElement(HealthIcon) : createElement('div')));
      const icon = () => container.querySelector<HTMLElement>(`button[aria-label="${m.status_icon_label()}"]`)!;
      await show(true);
      expect(icon().textContent).toBe('1');
      await show(false);
      // Daqui em diante a leitura nova nunca chega.
      calls.getStatus.mockReturnValue(new Promise(() => {}));
      t += 29_000;
      await show(true);
      expect(icon().textContent).toBe('1');
      await show(false);
      t += 2_000;
      await show(true);
      expect(icon().getAttribute('aria-valuetext')).toBeNull();
      expect(icon().textContent).toBe('');
    } finally {
      now.mockRestore();
    }
  });

  describe('com relógio falso', () => {
    beforeEach(() => { vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] }); });
    afterEach(() => { vi.useRealTimers(); });
    const tick = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

    it('SSE mudo: o vigia fecha e relê; ping zera o vigia', async () => {
      const first = fakeSource();
      calls.getStatus.mockResolvedValue(FIXTURE);
      calls.openStream.mockReturnValueOnce(first).mockReturnValue(fakeSource());
      const c = await mount();
      expect(c.textContent).toContain(m.status_pc_live());
      await tick(STATUS_WATCHDOG_MS - 1000);
      await act(async () => first.emit('ping', ''));
      await tick(STATUS_WATCHDOG_MS - 1000);
      expect(first.close).not.toHaveBeenCalled();
      await tick(1000);
      expect(first.close).toHaveBeenCalled();
      expect(c.textContent).not.toContain(m.status_pc_live());
      expect(c.textContent).toContain(m.status_cpu_groups());
      expect(calls.getStatus).toHaveBeenCalledTimes(1);
      await tick(1000);
      expect(calls.getStatus).toHaveBeenCalledTimes(2);
      expect(calls.openStream).toHaveBeenCalledTimes(2);
      expect(c.textContent).toContain(m.status_pc_live());
    });

    it('"Ver no Status" abre diretamente o detalhe e consome o pedido uma vez', async () => {
      calls.params = { jump: 'machines' };
      calls.getStatus.mockResolvedValue(FIXTURE);
      const source = fakeSource();
      calls.openStream.mockReturnValue(source);
      const c = await mount();
      expect(c.textContent).toContain(m.status_machines_outdated());
      expect(calls.setParams).toHaveBeenCalledExactlyOnceWith({ jump: undefined });
      await tap(c, m.native_settings_back());
      await act(async () => source.emit('status', JSON.stringify(FIXTURE)));
      expect(c.textContent).toContain(m.status_cpu_groups());
      expect(c.textContent).not.toContain(m.status_machines_outdated());
    });

    it('primeira leitura em falha: mostra o erro e tenta de novo sozinha, com o mesmo recuo', async () => {
      const boom = Object.assign(new Error('500: boom'), { status: 500 });
      calls.getStatus.mockRejectedValueOnce(boom).mockRejectedValueOnce(boom).mockResolvedValue(FIXTURE);
      calls.openStream.mockReturnValue(fakeSource());
      const c = await mount();
      expect(c.textContent).toContain(m.status_error_title());
      await tick(1000);
      expect(calls.getStatus).toHaveBeenCalledTimes(2);
      expect(c.textContent).toContain(m.status_error_title());
      await tick(1999);
      expect(calls.getStatus).toHaveBeenCalledTimes(2);
      await tick(1);
      expect(calls.getStatus).toHaveBeenCalledTimes(3);
      expect(c.textContent).toContain(m.status_cpu_groups());
    });

    it('troca do leve para o completo com a releitura em falha: a tela não usa o retrato leve e tenta de novo', async () => {
      calls.getStatus.mockResolvedValueOnce(FIXTURE)
        .mockRejectedValueOnce(Object.assign(new Error('500: boom'), { status: 500 })).mockResolvedValue(FIXTURE);
      calls.openStream.mockImplementation(() => fakeSource());
      const container = document.createElement('div');
      const root = createRoot(container);
      roots.add(root);
      const render = (screen: boolean) => act(async () => root.render(createElement('div', null,
        createElement(HealthIcon), screen ? createElement(StatusScreen) : null)));
      await render(false);
      await render(true);
      expect(calls.getStatus).toHaveBeenCalledTimes(2);
      expect(container.textContent).not.toContain(m.status_cpu_groups());
      expect(container.textContent).toContain(m.status_error_title());
      expect(container.querySelector(`button[aria-label="${m.status_icon_label()}"]`)?.textContent, 'o ícone segue com o retrato leve').toBe('1');
      await tick(1000);
      expect(calls.getStatus).toHaveBeenCalledTimes(3);
      expect(calls.getStatus).toHaveBeenLastCalledWith(a, FULL);
      expect(container.textContent).toContain(m.status_cpu_groups());
    });

    it('sem leitura boa por 30 s com a conexão aberta, o retrato sai e o erro aparece', async () => {
      vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
      const source = fakeSource();
      calls.getStatus.mockResolvedValueOnce(FIXTURE).mockRejectedValue(Object.assign(new Error('500: boom'), { status: 500 }));
      calls.openStream.mockReturnValueOnce(source).mockReturnValue(fakeSource());
      const c = await mount();
      await act(async () => source.onerror?.(new Event('error')));
      await tick(29_000);
      expect(calls.getStatus.mock.calls.length).toBeGreaterThan(2);
      expect(c.textContent).toContain(m.status_cpu_groups());
      expect(c.textContent).not.toContain(m.status_error_title());
      await tick(2_000);
      expect(c.textContent).not.toContain(m.status_cpu_groups());
      expect(c.textContent).toContain(m.status_error_title());
    });

    for (const how of ['ping', 'queda'] as const) {
      it(`estacionado com a tela aberta (${how}): fecha o SSE, mostra parado e não tenta de novo`, async () => {
        const source = fakeSource();
        calls.getStatus.mockResolvedValue(FIXTURE);
        calls.openStream.mockReturnValue(source);
        const c = await mount();
        calls.parked.mockReturnValue(true);
        await act(async () => { if (how === 'ping') source.emit('ping', ''); else source.onerror?.(new Event('error')); });
        expect(source.close).toHaveBeenCalled();
        expect(c.textContent).toContain(m.status_down_title({ server: 'Casa' }));
        await tick(60_000);
        expect(calls.getStatus).toHaveBeenCalledTimes(1);
        expect(calls.openStream).toHaveBeenCalledTimes(1);
      });
    }
  });
});
