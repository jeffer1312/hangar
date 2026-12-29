// @vitest-environment happy-dom
import { act, createElement, useContext } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { PauseOffScreen, ScrollWatch, useOnScreen } from './onScreen';
import { WorkingMarkPaused } from './WorkingMark';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: ReturnType<typeof createRoot> | null = null;

afterEach(() => {
  act(() => root?.unmount());
  root = null;
  vi.restoreAllMocks();
});

describe('useOnScreen / PauseOffScreen', () => {
  it('quando active é false não se inscreve no ScrollWatch nem arma timer', () => {
    const subscribe = vi.fn(() => () => {});
    let seen = false;
    function Probe() {
      seen = useOnScreen(false).visible;
      return createElement('div');
    }
    const container = document.createElement('div');
    root = createRoot(container);
    act(() => root!.render(
      createElement(ScrollWatch.Provider, { value: { subscribe } }, createElement(Probe)),
    ));
    expect(seen).toBe(true);
    expect(subscribe).not.toHaveBeenCalled();
  });

  it('quando active é true se inscreve no ScrollWatch e não falha sem measureInWindow', () => {
    const unsub = vi.fn();
    const subscribe = vi.fn(() => unsub);
    let pausedInside = true;
    function Child() {
      pausedInside = useContext(WorkingMarkPaused);
      return createElement('span');
    }
    const container = document.createElement('div');
    root = createRoot(container);
    act(() => root!.render(
      createElement(ScrollWatch.Provider, { value: { subscribe } },
        createElement(PauseOffScreen, { children: createElement(Child) })),
    ));
    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(pausedInside).toBe(false);
    act(() => root!.unmount());
    root = null;
    expect(unsub).toHaveBeenCalledTimes(1);
  });
});
