// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('react-native-reanimated', async (original) => (await import('../mainMachine/motion.nativeSetup')).withMotion(await original<object>()));
// As imagens entram por `require`, que só o Metro sabe ler.
vi.mock('../outsideApps/AppLogo', () => ({ AppLogo: () => null }));

import { moving } from '../mainMachine/motion.nativeSetup';
import { frameAt, OutsideAppsAnimation } from './OutsideAppsAnimation';

const app = { app: 'Muse' };
const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let container: HTMLDivElement;
let unmount: () => void;
async function render() {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  await act(async () => root.render(createElement(OutsideAppsAnimation, { width: 340 })));
}
const text = () => container.textContent ?? '';
const pass = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const other = () => [...container.querySelectorAll('span')].find((one) => one.textContent === 'ChatGPT');

beforeEach(() => {
  vi.useFakeTimers();
  // O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
  proto.measureInWindow = (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);
});
afterEach(() => { unmount(); delete proto.measureInWindow; moving.on = false; vi.useRealTimers(); });

it('movimento reduzido para no conectado, com a sessão dele à vista', async () => {
  await render();
  await pass(3_000);
  expect(text()).toContain(m.outside_apps_done_title(app));
  expect(text()).toContain(m.outside_apps_connected());
  expect(text()).toContain(m.outside_apps_news_sample_session());
});

it('em movimento, escolhe, mostra o código, conecta, abre a sessão e recomeça do zero', async () => {
  moving.on = true;
  await render();
  await pass(500);
  expect(text()).toContain(m.outside_apps_intro_title());
  await pass(2_700);
  expect(text()).toContain(m.outside_apps_steps_title(app));
  await pass(2_000);
  expect(text()).toContain(m.outside_apps_allow_body({ code: '4821' }));
  await pass(1_000);
  expect(text()).toContain(m.outside_apps_linking_title(app));
  await pass(2_000);
  expect(text()).toContain(m.outside_apps_done_title(app));
  expect(text()).not.toContain(m.outside_apps_news_sample_session());
  await pass(1_200);
  expect(text()).toContain(m.outside_apps_news_sample_session());
  const before = other();
  expect(before).toBeDefined();
  await pass(2_500);
  expect(text()).toContain(m.outside_apps_intro_title());
  // As peças do palco só andam para a frente: a volta seguinte precisa de um palco novo.
  expect(other()).toBeDefined();
  expect(other()).not.toBe(before);
});

it('só autoriza depois do pedido, e a sessão só aparece com ele conectado', () => {
  expect([0, 2.2, 2.9, 3.7, 4.7, 5.7, 8.2, 9.7].map((t) => frameAt(t).phase)).toEqual(['choose', 'choose', 'steps', 'steps', 'allow', 'linking', 'done', 'done']);
  expect(frameAt(8.2).session).toBe(false);
  expect(frameAt(9.7)).toEqual({ picked: true, phase: 'done', waiting: true, beats: 2, session: true });
});
