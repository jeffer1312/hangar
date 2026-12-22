// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { DreamStatus, Server } from '@hangar/core';

const h = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  const focus = {
    on: true,
    subscribe: (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; },
    set(on: boolean) { focus.on = on; for (const listener of listeners) listener(); },
  };
  const server = { id: 's1', label: 'A', baseUrl: 'https://a.test', token: 't' } as Server;
  return { focus, store: { servers: [server], active: () => server }, config: vi.fn(), status: vi.fn() };
});
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getDreamConfig: h.config, getDreamStatus: h.status, openDreamEvents: () => ({ close: () => {}, onerror: null }),
}));
vi.mock('expo-router', async () => {
  const { useEffect, useSyncExternalStore } = await import('react');
  return {
    useFocusEffect: (run: () => void | (() => void)) => {
      const on = useSyncExternalStore(h.focus.subscribe, () => h.focus.on);
      useEffect(() => (on ? run() : undefined), [on, run]);
    },
  };
});
vi.mock('../../stores/servers', () => ({
  useServers: (select: (store: typeof h.store) => unknown) => select(h.store),
  ownServers: (list: Server[]) => list,
}));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { success: vi.fn() } }));

import { useDream, type Dream } from './useDream';

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
const status = (sessions: number | null): DreamStatus => ({
  month: { month: '', key_usd: 0, account_usd: 0 }, running: null, suggestions: [], last_round_at: null,
  projects: [{ id: 'memory:a', name: 'a', machines: [], new_sessions: sessions, enabled: true, mode: 'key', last_dream_at: null, last_cost_usd: 0,
    last_run_id: null, last_error: null, needs_confirm: false }],
});
let dream!: Dream;
let root!: Root;
function Probe() { dream = useDream(); return null; }
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

beforeEach(() => {
  vi.useFakeTimers();
  h.focus.on = true;
  h.config.mockReset().mockResolvedValue({ machine: '', this_machine: 'm' });
  h.status.mockReset();
  root = createRoot(document.createElement('div'));
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.useRealTimers();
});

it('relê sozinho, cada vez mais espaçado, até a contagem do projeto ligado chegar', async () => {
  h.status.mockResolvedValueOnce(status(null)).mockResolvedValueOnce(status(null)).mockResolvedValue(status(2));
  await act(async () => root.render(createElement(Probe)));
  await pass(0);
  expect(h.status).toHaveBeenCalledTimes(1);
  await pass(2_999);
  expect(h.status).toHaveBeenCalledTimes(1);
  await pass(1);
  expect(h.status).toHaveBeenCalledTimes(2);
  await pass(10_000);
  expect(h.status).toHaveBeenCalledTimes(3);
  expect(dream.status?.projects[0].new_sessions).toBe(2);
  await pass(120_000);
  expect(h.status).toHaveBeenCalledTimes(3);
});

it('ação que termina depois de sair da tela não deixa releitura armada', async () => {
  h.status.mockResolvedValue(status(null));
  await act(async () => root.render(createElement(Probe)));
  await pass(0);
  let finish!: () => void;
  let done!: Promise<boolean>;
  act(() => { done = dream.act(() => new Promise<void>((resolve) => { finish = resolve; })); });
  act(() => h.focus.set(false));
  const before = h.status.mock.calls.length;
  await act(async () => { finish(); await done; });
  expect(h.status).toHaveBeenCalledTimes(before + 1);
  await pass(120_000);
  expect(h.status).toHaveBeenCalledTimes(before + 1);
});
