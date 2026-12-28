import { afterEach, beforeEach, expect, test, vi } from 'vitest';

const recorded = vi.hoisted(() => [] as Record<string, unknown>[]);
const ui = vi.hoisted(() => ({ done: null as null | ((worst: number) => void) }));
vi.mock('@hangar/core', () => ({ registrarDiag: (event: Record<string, unknown>) => { recorded.push(event); } }));
vi.mock('./appMemory', () => ({
  memoryFields: async () => ({ app_mem: 812, uptime_min: 40, chats_closed: 12, detalhe: 'mem=812' }),
}));
vi.mock('./uiRuntime', () => ({
  watchUiFrames: (_period: number, done: (worst: number) => void) => { ui.done = done; },
}));

import { chatLeaving, listFocused } from './listReturn';

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'setInterval', 'clearInterval', 'Date'] });
  vi.stubGlobal('requestAnimationFrame', (frame: () => void) => setTimeout(frame, 16));
  recorded.length = 0;
});
afterEach(() => { vi.unstubAllGlobals(); vi.useRealTimers(); });

test('records how long the list took and the longest frozen frame', async () => {
  chatLeaving();
  vi.advanceTimersByTime(300);
  listFocused();
  vi.advanceTimersByTime(100);
  ui.done!(900);
  await Promise.resolve();
  await Promise.resolve();
  expect(recorded).toHaveLength(1);
  expect(recorded[0]).toMatchObject({ evento: 'lista.returned', nivel: 'aviso', freeze_ms: 900, app_mem: 812, chats_closed: 12 });
  expect(recorded[0]!.ms).toBeGreaterThanOrEqual(300);
  expect(recorded[0]!.ms).toBeLessThan(400);
});

test('leaving a chat for another screen records nothing', () => {
  chatLeaving();
  vi.advanceTimersByTime(1500);
  ui.done!(20);
  expect(recorded).toHaveLength(0);
});

test('the list gaining focus without a chat closing records nothing', () => {
  listFocused();
  vi.advanceTimersByTime(100);
  expect(recorded).toHaveLength(0);
});
