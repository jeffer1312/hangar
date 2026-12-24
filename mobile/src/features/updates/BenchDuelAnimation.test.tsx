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

const { BenchDuelAnimation, votingAt } = await import('./BenchDuelAnimation');

const NAMES = [m.news_bench_duel_agent_a(), m.news_bench_duel_agent_b()];
const proto = HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown };
let container: HTMLDivElement;
let unmount: () => void;
const render = () => {
  container = document.createElement('div');
  const root = createRoot(container);
  unmount = () => act(() => root.unmount());
  act(() => root.render(createElement(BenchDuelAnimation, { width: 340 })));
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
  expect(text()).toContain(m.native_bench_duel_won_one({ name: NAMES[0] }));
  expect(text()).not.toContain(m.native_bench_duel_which());
});

it('em movimento, os nomes só aparecem depois do voto', () => {
  motion.reduced = false;
  render();
  expect(text()).toContain(m.news_bench_duel_page_a());
  for (const name of NAMES) expect(text()).not.toContain(name);
  act(() => { vi.advanceTimersByTime(1500); });
  expect(text()).toContain(m.news_bench_duel_page_b());
  act(() => { vi.advanceTimersByTime(3000); });
  for (const name of NAMES) expect(text()).toContain(name);
});

it('o roteiro mostra a A, a B e a A de novo antes do voto', () => {
  expect([0, 1.5, 2.5, 3].map(votingAt)).toEqual([
    { side: 'a', voted: false }, { side: 'b', voted: false }, { side: 'a', voted: false }, { side: 'a', voted: true },
  ]);
  expect(votingAt(4)).toBeNull();
});
