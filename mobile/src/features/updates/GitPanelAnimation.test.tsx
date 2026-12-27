// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

const motion = vi.hoisted(() => ({ reduced: true }));
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('react-native-reanimated', async (original) => ({ ...(await original<object>()), useReducedMotion: () => motion.reduced }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { GitPanelAnimation } = await import('./GitPanelAnimation');

const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let container: HTMLDivElement;
let unmount: () => void;
const render = () => {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  act(() => root.render(createElement(GitPanelAnimation, { width: 340 })));
};

beforeEach(() => {
  vi.useFakeTimers();
  proto.measureInWindow = (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 140);
});
afterEach(() => { unmount(); delete proto.measureInWindow; vi.useRealTimers(); });

it('movimento reduzido mostra os commits esperando o envio', () => {
  motion.reduced = true;
  render();
  expect(container.textContent).toContain(m.mobile_git_send_n({ n: 3 }));
});

it('em movimento, o cartão termina em dia', () => {
  motion.reduced = false;
  render();
  expect(container.textContent).toContain(m.mobile_git_send_n({ n: 3 }));
  act(() => { vi.advanceTimersByTime(3100); });
  expect(container.textContent).toContain(m.mobile_git_even());
});
