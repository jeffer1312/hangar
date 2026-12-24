// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

const motion = vi.hoisted(() => ({ reduced: true }));
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('react-native-reanimated', async (original) => ({ ...(await original<object>()), useReducedMotion: () => motion.reduced }));
// O ServerConfigParts traz a casca das páginas (Pagina, Screen, fundo), que não carrega no vitest.
vi.mock('../config/ServerConfigParts', () => ({
  BlockHead: () => null, Muted: ({ children }: { children: ReactNode }) => createElement('p', null, children), useInputStyle: () => ({}),
}));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { BenchRequestAnimation, choosingAt } = await import('./BenchRequestAnimation');

const NAMES = [m.news_bench_duel_agent_a(), m.news_bench_duel_agent_b()];
const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let container: HTMLDivElement;
let unmount: () => void;
const render = () => {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  act(() => root.render(createElement(BenchRequestAnimation, { width: 340 })));
};
const text = () => container.textContent ?? '';

beforeEach(() => {
  vi.useFakeTimers();
  // O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
  proto.measureInWindow = (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);
});
afterEach(() => { unmount(); delete proto.measureInWindow; vi.useRealTimers(); });

it('movimento reduzido mostra o quadro final, com os nomes de quem fez', () => {
  motion.reduced = true;
  render();
  for (const name of NAMES) expect(text()).toContain(name);
  expect(text()).toContain(m.native_bench_request_won({ name: NAMES[0] }));
  expect(text()).not.toContain(m.native_bench_request_which());
});

it('em movimento, os nomes só aparecem depois da escolha entre a página e o texto', () => {
  motion.reduced = false;
  render();
  expect(text()).toContain(m.news_bench_request_page());
  act(() => { vi.advanceTimersByTime(2000); });
  expect(text()).toContain(m.news_bench_request_text());
  for (const name of NAMES) expect(text()).not.toContain(name);
  act(() => { vi.advanceTimersByTime(2600); });
  for (const name of NAMES) expect(text()).toContain(name);
});

it('o roteiro mostra a A, a B e a A de novo antes da escolha', () => {
  expect([0, 2, 3, 3.6].map(choosingAt)).toEqual([
    { side: 'a', picked: false }, { side: 'b', picked: false }, { side: 'a', picked: false }, { side: 'a', picked: true },
  ]);
  expect(choosingAt(5)).toBeNull();
});
