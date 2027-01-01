// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import type { GestureType } from 'react-native-gesture-handler';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('react-native-gesture-handler', async () => {
  const GestureObjects = await (await import('../../tests/realGestures')).realGestures();
  return { Gesture: GestureObjects };
});
const style = vi.hoisted(() => ({ read: () => ({ transform: [] as Record<string, number>[] }) }));
vi.mock('react-native-reanimated', async (original) => ({
  ...await original<object>(), useAnimatedStyle: (fn: typeof style.read) => { style.read = fn; return {}; },
}));

import { clampPan, panLimits, useVideoZoom } from './zoom';

async function mount() {
  const onPinch = vi.fn();
  let zoom!: ReturnType<typeof useVideoZoom>;
  function Probe() { zoom = useVideoZoom(16 / 9, onPinch); return null; }
  const root = createRoot(document.createElement('div'));
  await act(async () => root.render(createElement(Probe)));
  const find = (name: string) => (zoom.gesture.toGestureArray() as GestureType[]).find((g) => g.handlerName === name)!;
  const send = (name: string, phase: 'onStart' | 'onUpdate' | 'onEnd', e: object = {}) =>
    act(() => (find(name).handlers[phase] as ((e: object, ok: boolean) => void) | undefined)?.(e, true));
  const pinch = (to: number, focalX: number, toX = focalX) => {
    const e = (scale: number, x: number) => ({ scale, focalX: x, focalY: 90, numberOfPointers: 2 });
    send('PinchGestureHandler', 'onStart', e(1, focalX));
    send('PinchGestureHandler', 'onUpdate', e(to, toX));
    send('PinchGestureHandler', 'onEnd', e(to, toX));
  };
  act(() => zoom.layout(320, 180));
  const shown = () => Object.assign({}, ...style.read().transform) as { scale: number; translateX: number; translateY: number };
  return { zoom: () => zoom, find, send, pinch, shown, onPinch, done: () => act(async () => root.unmount()) };
}

it('keeps the point between the fingers in place and never shows the border of the video', async () => {
  const v = await mount();
  v.pinch(2, 240);
  expect(v.shown()).toMatchObject({ scale: 2, translateX: -80 });
  expect(v.onPinch).toHaveBeenCalledTimes(1);
  v.send('PanGestureHandler', 'onStart');
  v.send('PanGestureHandler', 'onUpdate', { translationX: -500, translationY: 20 });
  expect(v.shown()).toMatchObject({ translateX: -160, translateY: 20 });
  await v.done();
});

it('pans only while zoomed, and pinching back returns the video to its place', async () => {
  const v = await mount();
  const pans = () => (v.find('PanGestureHandler').config as { enabled?: boolean }).enabled;
  expect(pans()).toBe(false);
  v.pinch(3, 300);
  expect(pans()).toBe(true);
  v.pinch(0.2, 160);
  expect(pans()).toBe(false);
  expect(v.shown()).toMatchObject({ scale: 1, translateX: 0, translateY: 0 });
  await v.done();
});

it('turning the phone drops the zoom, and a finger lifted mid-pinch does not move the video', async () => {
  const v = await mount();
  v.pinch(2, 240);
  const before = v.shown();
  v.send('PinchGestureHandler', 'onUpdate', { scale: 2, focalX: 10, focalY: 10, numberOfPointers: 1 });
  expect(v.shown()).toEqual(before);
  act(() => v.zoom().layout(700, 320));
  expect(v.shown()).toMatchObject({ scale: 1, translateX: 0, translateY: 0 });
  await v.done();
});

it('the zoomed pan stops at the edge of the scaled image', () => {
  // Caixa 400×800, foto 1000×500 (aparece 400×200). Em 2×: 800×400, sobram 200 de cada lado e nada na vertical.
  expect(panLimits(400, 800, 1000, 500, 2)).toEqual({ x: 200, y: 0 });
  // Antes de a foto carregar, vale a caixa inteira.
  expect(panLimits(400, 800, 0, 0, 2)).toEqual({ x: 200, y: 400 });
  // Caixa sem medida não limita.
  expect(panLimits(0, 0, 1000, 500, 2)).toEqual({ x: Infinity, y: Infinity });
  expect(clampPan(350, 200)).toBe(200);
  expect(clampPan(-350, 200)).toBe(-200);
  expect(clampPan(120, 200)).toBe(120);
  expect(clampPan(50, 0)).toBe(0);
});
