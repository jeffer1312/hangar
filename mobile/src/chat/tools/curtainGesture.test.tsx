// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import type { PanGesture } from 'react-native-gesture-handler';
import type { WebView } from 'react-native-webview';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('react-native-gesture-handler', async () => {
  const { createRequire } = await import('node:module');
  const { GestureObjects } = await vi.importActual<{ GestureObjects: unknown }>(
    createRequire(import.meta.url).resolve('react-native-gesture-handler/lib/module/handlers/gestures/gestureObjects.js'),
  );
  return { Gesture: GestureObjects };
});

import { useCurtainGesture } from './curtainGesture';

async function mount() {
  const injectJavaScript = vi.fn();
  const web = { current: { injectJavaScript } as unknown as WebView };
  let hook!: ReturnType<typeof useCurtainGesture>;
  function Probe() { hook = useCurtainGesture(web); return null; }
  const root = createRoot(document.createElement('div'));
  await act(async () => root.render(createElement(Probe)));
  act(() => hook.onStages([[0, 100, 300, 200, 50], [0, 400, 300, 200, 20]]));
  const manager = { activate: vi.fn(), fail: vi.fn() };
  const call = (name: 'onTouchesDown' | 'onTouchesMove' | 'onUpdate', e: object) =>
    ((hook.gesture as PanGesture).handlers as unknown as Record<string, (e: object, m: object) => void>)[name](e, manager);
  const touch = (name: 'onTouchesDown' | 'onTouchesMove', x: number, y: number, n = 1) => call(name, { allTouches: [{ x, y }], numberOfTouches: n });
  return { hook: () => hook, touch, drag: (x: number) => call('onUpdate', { x }), manager, injectJavaScript, done: () => act(async () => root.unmount()) };
}

it('takes the finger on the line at the first touch and keeps its distance to the line', async () => {
  const v = await mount();
  v.touch('onTouchesDown', 160, 150);
  expect(v.manager.activate).toHaveBeenCalledTimes(1);
  // Pego na linha, descer ou subir não devolve o dedo à rolagem.
  v.touch('onTouchesMove', 162, 190);
  expect(v.manager.fail).not.toHaveBeenCalled();
  v.drag(190);
  expect(v.injectJavaScript.mock.lastCall![0]).toContain('__hangarCurtain(0,60.00)');
  v.drag(9999);
  expect(v.injectJavaScript.mock.lastCall![0]).toContain('__hangarCurtain(0,100.00)');
  // A linha ficou no fim: o próximo toque pega onde ela está, sem novo aviso da página.
  v.touch('onTouchesDown', 290, 150);
  expect(v.manager.activate).toHaveBeenCalledTimes(2);
  await v.done();
});

it('away from the line a finger going down scrolls the chat and one going sideways drags the right curtain', async () => {
  const v = await mount();
  v.touch('onTouchesDown', 200, 450);
  v.touch('onTouchesMove', 203, 470);
  expect(v.manager.activate).not.toHaveBeenCalled();
  expect(v.manager.fail).toHaveBeenCalledTimes(1);
  v.touch('onTouchesDown', 200, 450);
  v.touch('onTouchesMove', 210, 452);
  expect(v.manager.activate).toHaveBeenCalledTimes(1);
  v.drag(210);
  expect(v.injectJavaScript.mock.lastCall![0]).toContain('__hangarCurtain(1,70.00)');
  await v.done();
});

it('leaves alone touches outside the curtains, a second finger and the side by side mode', async () => {
  const v = await mount();
  v.touch('onTouchesDown', 150, 20);
  v.touch('onTouchesDown', 150, 150, 2);
  expect(v.manager.fail).toHaveBeenCalledTimes(2);
  expect(v.manager.activate).not.toHaveBeenCalled();
  act(() => v.hook().onStages([]));
  expect(((v.hook().gesture as PanGesture).config as { enabled?: boolean }).enabled).toBe(false);
  await v.done();
});
