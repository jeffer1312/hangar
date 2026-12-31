// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const ui = vi.hoisted(() => ({
  reduced: false,
  repeat: vi.fn(), cancel: vi.fn(),
}));
vi.mock('react-native-reanimated', async () => {
  const { useState, createElement } = await import('react');
  return {
    default: { View: ({ children }: { children?: ReactNode }) => createElement('div', { 'data-animated-view': true }, children),
      createAnimatedComponent: (component: unknown) => component },
    Easing: { linear: (x: number) => x, quad: (x: number) => x, out: (f: unknown) => f, bezierFn: () => (x: number) => x },
    useAnimatedStyle: (fn: () => unknown) => fn(),
    useReducedMotion: () => ui.reduced,
    // O driver é a fronteira: animação vira objeto opaco, só número atribuído direto muda o valor.
    useSharedValue: (v: number) => useState(() => {
      let current = v;
      return { get value() { return current; }, set value(next: number) { if (typeof next === 'number') current = next; } };
    })[0],
    withTiming: (...args: unknown[]) => ({ timing: args }),
    withRepeat: (...args: unknown[]) => { ui.repeat(...args); return { repeat: args }; },
    cancelAnimation: (value: unknown) => ui.cancel(value),
  };
});

const { VoiceBars } = await import('./VoiceBars');
const { WorkingMarkPaused } = await import('../../ui/WorkingMark');

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement('div');
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  ui.reduced = false;
  vi.clearAllMocks();
});
const render = (paused = false) => act(() => root.render(
  createElement(WorkingMarkPaused.Provider, { value: paused }, createElement(VoiceBars, { color: '#fff', count: 5, height: 16 }))));

it('onda contínua roda na UI e desliga quando a tela sai de vista', () => {
  render();
  expect(ui.repeat).toHaveBeenCalledWith(expect.anything(), -1, false);
  expect(host.querySelectorAll('[data-animated-view]')).toHaveLength(5);
  ui.repeat.mockClear();
  render(true);
  expect(ui.cancel).toHaveBeenCalled();
  expect(ui.repeat).not.toHaveBeenCalled();
});

it('movimento reduzido não liga relógio', () => {
  ui.reduced = true;
  render();
  expect(ui.repeat).not.toHaveBeenCalled();
});
