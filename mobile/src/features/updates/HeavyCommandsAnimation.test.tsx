// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('react-native-reanimated', async (original) => (await import('../mainMachine/motion.nativeSetup')).withMotion(await original<object>()));

import { moving } from '../mainMachine/motion.nativeSetup';
import { frameAt, HeavyCommandsAnimation } from './HeavyCommandsAnimation';

const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let container: HTMLDivElement;
let unmount: (() => void) | undefined;
async function render() {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  await act(async () => root.render(createElement(HeavyCommandsAnimation, { width: 340 })));
}
const text = () => container.textContent ?? '';
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const chosen = () => container.querySelector('[role="radio"][aria-checked="true"]')?.getAttribute('aria-label');

beforeEach(() => {
  vi.useFakeTimers();
  // O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
  proto.measureInWindow = (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 300);
});
afterEach(() => { unmount?.(); unmount = undefined; delete proto.measureInWindow; moving.on = false; vi.useRealTimers(); });

it('movimento reduzido para no teste rodando, com o tempo parado', async () => {
  await render();
  await pass(5_000);
  expect(text()).toContain(m.heavy_running_one());
  expect(text()).toContain('cargo test');
  expect(text()).toContain(m.heavy_from({ machine: m.news_rows_sample_machine() }));
  expect(text()).toContain('0:07');
  expect(chosen()).toBe(m.heavy_role_help());
});

it('em movimento, escolhe, grava, recebe o teste e volta a ficar livre', async () => {
  moving.on = true;
  await render();
  await pass(600);
  expect(chosen()).toBe(m.heavy_role_off());
  expect(text()).toContain(m.heavy_running_none());
  await pass(800);
  expect(chosen()).toBe(m.heavy_role_help());
  expect(text()).toContain(m.heavy_saving());
  await pass(700);
  expect(text()).toContain(m.heavy_role_help_desc());
  expect(text()).toContain(m.heavy_free());
  await pass(2_000);
  expect(text()).toContain('cargo test');
  expect(text()).toMatch(/0:0\d/);
  await pass(3_000);
  expect(text()).not.toContain('cargo test');
});

it('o roteiro só roda o teste depois de gravar a escolha', () => {
  expect([0, 1.3, 2, 3, 7].map(frameAt)).toEqual([
    { helps: false, saving: false, running: false }, { helps: true, saving: true, running: false }, { helps: true, saving: false, running: false },
    { helps: true, saving: false, running: true }, { helps: true, saving: false, running: false },
  ]);
});
