// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const ui = vi.hoisted(() => ({ reduced: false, start: vi.fn(), stop: vi.fn(), timing: vi.fn(), entry: vi.fn(), cancel: vi.fn(), frame: vi.fn() }));
vi.mock('react-native', async (original) => {
  const real = await original<typeof import('react-native')>();
  const { createElement } = await import('react');
  return { ...real, Animated: { ...real.Animated,
    View: ({ children, style }: { children: ReactNode; style: unknown[] }) => createElement('div', { 'data-animated-view': JSON.stringify(style[1]) }, children),
    timing: (...args: unknown[]) => { ui.timing(...args); return {}; },
    loop: () => ({ start: ui.start, stop: ui.stop }) } };
});
vi.mock('react-native-reanimated', async () => {
  const { useState } = await import('react');
  return {
    default: { createAnimatedComponent: (component: unknown) => component },
    Easing: { linear: (x: number) => x, bezierFn: () => (x: number) => x },
    useAnimatedProps: (fn: () => unknown) => fn(),
    useReducedMotion: () => ui.reduced,
    useSharedValue: (value: number) => useState(() => ({ value }))[0],
    withTiming: (to: number, config: unknown) => { ui.entry(to, config); return to; },
    cancelAnimation: ui.cancel,
    useFrameCallback: ui.frame,
  };
});
vi.mock('react-native-svg', async () => {
  const { createElement } = await import('react');
  return {
    default: ({ children }: { children: ReactNode }) => createElement('svg', null, children),
    Path: ({ animatedProps }: { animatedProps: object }) => createElement('path', animatedProps),
  };
});

import { arcTurn, WorkingMark, WorkingMarkPaused } from './WorkingMark';

let root: ReturnType<typeof createRoot> | null = null;
let container: HTMLDivElement;
beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => {
  act(() => root?.unmount());
  root = null;
  vi.useRealTimers();
  ui.reduced = false;
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});
function render(paused: boolean) {
  const el = createElement(WorkingMarkPaused.Provider, { value: paused }, createElement(WorkingMark, { color: '#fff' }));
  if (!root) {
    container = document.createElement('div');
    root = createRoot(container);
  }
  act(() => root!.render(el));
}

it('o giro roda no driver nativo, em Views externas, depois da entrada e sem relógio JS por quadro', () => {
  render(false);
  expect(ui.start).not.toHaveBeenCalled();
  vi.advanceTimersByTime(900);
  expect(ui.start).toHaveBeenCalledTimes(1);
  expect(ui.timing).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ duration: 3200, useNativeDriver: true }));
  expect(container.querySelectorAll('[data-animated-view] svg').length).toBe(3);
  expect(container.querySelector('svg[transform], path[transform]')).toBeNull();
  expect(ui.frame).not.toHaveBeenCalled();
});

it('fora da vista não inicia; ao esconder ou sair da tela, para o giro e a entrada', () => {
  render(true);
  vi.advanceTimersByTime(5000);
  expect(ui.start).not.toHaveBeenCalled();
  render(false);
  vi.advanceTimersByTime(2000);
  expect(ui.start).toHaveBeenCalledTimes(1);
  render(true);
  expect(ui.stop).toHaveBeenCalledTimes(1);
  expect(ui.cancel).toHaveBeenCalledTimes(1);
  // De volta à vista, segue do ponto em que parou, sem esperar a entrada outra vez.
  render(false);
  expect(ui.start).toHaveBeenCalledTimes(2);
  act(() => root!.unmount());
  root = null;
  expect(ui.stop).toHaveBeenCalledTimes(2);
});

it('sair da tela durante a entrada não deixa o giro começar depois', () => {
  render(false);
  act(() => root!.unmount());
  root = null;
  vi.advanceTimersByTime(5000);
  expect(ui.start).not.toHaveBeenCalled();
});

it('Reduzir Movimento mostra os arcos completos e não inicia animação', () => {
  ui.reduced = true;
  render(false);
  vi.advanceTimersByTime(5000);
  expect(ui.start).not.toHaveBeenCalled();
  expect(ui.entry).not.toHaveBeenCalled();
  expect(container.querySelectorAll('path').length).toBe(3);
  for (const path of container.querySelectorAll('path')) expect(path.getAttribute('d')).toContain('A');
  for (const view of container.querySelectorAll('[data-animated-view]')) {
    expect(JSON.parse(view.getAttribute('data-animated-view')!)).toEqual({ transform: [{ rotate: '0deg' }, { scale: 1 }] });
  }
});

it('o giro nunca anda para trás e fecha o ciclo em voltas inteiras', () => {
  for (const k of [0, 1, 2]) {
    let last = 0;
    for (let i = 0; i <= 100; i++) {
      const turn = arcTurn(k, i / 100);
      expect(turn).toBeGreaterThanOrEqual(last - 1e-6);
      last = turn;
    }
    expect(last % 360).toBeCloseTo(0);
  }
});

it('coberta no meio da entrada, espera só o que faltava dela', () => {
  render(false);
  vi.advanceTimersByTime(600);
  render(true);
  vi.advanceTimersByTime(5000);
  render(false);
  vi.advanceTimersByTime(299);
  expect(ui.start).not.toHaveBeenCalled();
  vi.advanceTimersByTime(2);
  expect(ui.start).toHaveBeenCalledTimes(1);
});
