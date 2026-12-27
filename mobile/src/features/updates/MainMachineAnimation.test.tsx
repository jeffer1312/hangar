// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('react-native-reanimated', async (original) => (await import('../mainMachine/motion.nativeSetup')).withMotion(await original<object>()));

import { moving } from '../mainMachine/motion.nativeSetup';
import { frameAt, MainMachineAnimation } from './MainMachineAnimation';

const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let container: HTMLDivElement;
let unmount: () => void;
async function render() {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  await act(async () => root.render(createElement(MainMachineAnimation, { width: 340 })));
}
const text = () => container.textContent ?? '';
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
/** O nome de uma das que recebem, dentro do palco. */
const receiver = () => [...container.querySelectorAll('span')].find((one) => one.textContent === m.news_tags_sample_machine());

beforeEach(() => {
  vi.useFakeTimers();
  // O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
  proto.measureInWindow = (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);
});
afterEach(() => { unmount(); delete proto.measureInWindow; moving.on = false; vi.useRealTimers(); });

it('movimento reduzido para no fim, com a principal marcada e as três à vista', async () => {
  await render();
  await pass(3_000);
  for (const name of [m.news_rows_sample_machine(), m.news_connect_sample_machine(), m.news_tags_sample_machine()]) expect(text()).toContain(name);
  expect(text()).toContain(m.main_machine_badge());
  expect(text()).toContain(m.main_machine_done_title());
  expect(text()).toContain(m.main_machine_done_body());
});

it('em movimento, escolhe, manda uma coisa de cada vez, termina e recomeça do zero', async () => {
  moving.on = true;
  await render();
  await pass(500);
  expect(text()).toContain(m.main_machine_choose_title());
  expect(text()).not.toContain(m.main_machine_badge());
  await pass(4_500);
  expect(text()).toContain(m.main_machine_linking_title());
  expect(text()).toContain(m.main_machine_step_settings());
  await pass(1_300);
  expect(text()).toContain(m.main_machine_step_keys());
  await pass(1_300);
  expect(text()).toContain(m.main_machine_step_rules());
  await pass(1_500);
  expect(text()).toContain(m.main_machine_done_title());
  const before = receiver();
  expect(before).toBeDefined();
  await pass(3_000);
  expect(text()).toContain(m.main_machine_choose_title());
  // As peças do palco só andam para a frente: a volta seguinte precisa de um palco novo.
  expect(receiver()).toBeDefined();
  expect(receiver()).not.toBe(before);
});

it('o roteiro só manda depois de ligar e só termina depois da última etapa', () => {
  expect([0, 2.5, 3.5, 5, 6.2, 7.5, 9].map(frameAt)).toEqual([
    { picked: false, phase: 'choose', beats: 0 }, { picked: true, phase: 'choose', beats: 0 }, { picked: true, phase: 'linking', beats: 0 },
    { picked: true, phase: 'linking', beats: 1 }, { picked: true, phase: 'linking', beats: 2 }, { picked: true, phase: 'linking', beats: 3 },
    { picked: true, phase: 'done', beats: 3 },
  ]);
});
