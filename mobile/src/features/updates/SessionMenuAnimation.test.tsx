// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

const motion = vi.hoisted(() => ({ reduced: true }));
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: () => null }));
vi.mock('../sessions/SessionAvatar', () => ({ SessionAvatar: () => null }));
vi.mock('react-native-reanimated', async (original) => ({ ...(await original<object>()), useReducedMotion: () => motion.reduced }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { SessionMenuAnimation } = await import('./SessionMenuAnimation');

// O palco no DOM do teste é uma div: a medida da tela vem daqui.
const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let top = 0;
let container: HTMLDivElement;
let unmount: () => void;
const render = () => {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  act(() => root.render(createElement(SessionMenuAnimation, { width: 340 })));
};
const place = (n: number) => container.querySelector(`[aria-label="${m.session_menu_position_of({ n: String(n), total: 4 })}"]`);
const auto = () => container.querySelector(`[aria-label="${m.auto_continue_toggle()}"]`)!.getAttribute('aria-checked');

beforeEach(() => {
  vi.useFakeTimers();
  top = 0;
  proto.measureInWindow = (done: (x: number, y: number, w: number, h: number) => void) => done(0, top, 340, 400);
});
afterEach(() => { unmount(); delete proto.measureInWindow; vi.useRealTimers(); });

it('movimento reduzido mostra o menu parado, com a sessão no lugar novo e o interruptor ligado', () => {
  motion.reduced = true;
  render();
  expect(place(1)).not.toBeNull();
  expect(auto()).toBe('true');
});

it('em movimento, a sessão sobe, o interruptor liga e o menu entra em Parear', () => {
  motion.reduced = false;
  render();
  expect(place(3)).not.toBeNull();
  expect(auto()).toBe('false');
  act(() => { vi.advanceTimersByTime(2100); });
  expect(place(1)).not.toBeNull();
  act(() => { vi.advanceTimersByTime(1500); });
  expect(auto()).toBe('true');
  act(() => { vi.advanceTimersByTime(1500); });
  expect(container.querySelector(`[aria-label="${m.native_par_convidar()}"]`)).not.toBeNull();
});

it('fora da tela o roteiro para no quadro parado', () => {
  motion.reduced = false;
  render();
  top = 5000;
  act(() => { vi.advanceTimersByTime(600); });
  expect(place(1)).not.toBeNull();
  act(() => { vi.advanceTimersByTime(7000); });
  expect(place(1)).not.toBeNull();
  expect(auto()).toBe('true');
});
