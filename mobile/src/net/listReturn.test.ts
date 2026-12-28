import { afterEach, beforeEach, expect, test, vi } from 'vitest';

const recorded = vi.hoisted(() => [] as Record<string, unknown>[]);
const app = vi.hoisted(() => ({ change: null as null | (() => void) }));
const ui = vi.hoisted(() => ({ done: null as null | ((worst: number) => void) }));
vi.mock('react-native', () => ({ AppState: { currentState: 'active',
  addEventListener: (_event: string, listener: () => void) => { app.change = listener; return { remove: () => {} }; } } }));
vi.mock('@hangar/core', () => ({ registrarDiag: (event: Record<string, unknown>) => { recorded.push(event); } }));
vi.mock('./appMemory', () => ({
  memoryFields: async () => ({ app_mem: 812, uptime_min: 40, chats_closed: 12, detalhe: 'mem=812' }),
}));
vi.mock('./uiRuntime', () => ({
  watchUiFrames: (_period: number, done: (worst: number) => void) => { ui.done = done; },
}));

import { chatLeaving, listFocused } from './listReturn';

const back = { data: { action: { type: 'GO_BACK' } } };
const settle = async () => { await Promise.resolve(); await Promise.resolve(); };

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] });
  vi.stubGlobal('requestAnimationFrame', (frame: () => void) => setTimeout(frame, 16));
  recorded.length = 0;
});
afterEach(() => { vi.unstubAllGlobals(); vi.useRealTimers(); });

test('records how long the list took and the longest frozen frame', async () => {
  chatLeaving(back);
  vi.advanceTimersByTime(300);
  listFocused();
  vi.advanceTimersByTime(100);
  ui.done!(900);
  await settle();
  expect(recorded).toHaveLength(1);
  expect(recorded[0]).toMatchObject({ evento: 'lista.returned', nivel: 'aviso', freeze_ms: 900, app_mem: 812, chats_closed: 12 });
  expect(recorded[0]!.ms).toBeGreaterThanOrEqual(300);
  expect(recorded[0]!.ms).toBeLessThan(400);
});

test('a freeze longer than the watch is still recorded once the list is drawn', async () => {
  chatLeaving(back);
  vi.advanceTimersByTime(3000);
  ui.done!(2900);
  listFocused();
  vi.advanceTimersByTime(100);
  await settle();
  expect(recorded).toHaveLength(1);
  expect(recorded[0]).toMatchObject({ nivel: 'aviso', freeze_ms: 2900 });
});

test('leaving the app right after going back is not a freeze', async () => {
  chatLeaving(back);
  listFocused();
  vi.advanceTimersByTime(100);
  app.change!();
  vi.advanceTimersByTime(600_000);
  ui.done!(600_000);
  await settle();
  expect(recorded).toHaveLength(0);
});

test('the native back gesture is left out: it only reports after the transition', async () => {
  ui.done = null;
  chatLeaving({ data: { action: { type: 'POP' } } });
  listFocused();
  vi.advanceTimersByTime(100);
  await settle();
  expect(ui.done).toBeNull();
  expect(recorded).toHaveLength(0);
});

test('leaving a chat for another screen records nothing, even if the list comes later', async () => {
  chatLeaving(back);
  vi.advanceTimersByTime(1500);
  ui.done!(20);
  vi.advanceTimersByTime(5000);
  listFocused();
  vi.advanceTimersByTime(100);
  await settle();
  expect(recorded).toHaveLength(0);
});

test('the list gaining focus without a chat closing records nothing', () => {
  listFocused();
  vi.advanceTimersByTime(100);
  expect(recorded).toHaveLength(0);
});
