// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { AppState, type AppStateStatus } from 'react-native';
import { expect, it, vi } from 'vitest';
import { useActivityRequest } from './useActivityRequest';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('leitura que começa em segundo plano sai de novo na volta em vez de vencer', async () => {
  vi.useFakeTimers();
  const listeners = new Set<(state: AppStateStatus) => void>();
  const spy = vi.spyOn(AppState, 'addEventListener').mockImplementation((_type, listener) => {
    listeners.add(listener);
    return { remove: () => { listeners.delete(listener); } } as ReturnType<typeof AppState.addEventListener>;
  });
  Object.assign(AppState, { currentState: 'background' });
  let read!: ReturnType<typeof useActivityRequest>;
  function Reader() { read = useActivityRequest(); return null; }
  const root = createRoot(document.createElement('div'));
  try {
    await act(async () => root.render(createElement(Reader)));
    const request = vi.fn<() => Promise<string>>().mockReturnValueOnce(new Promise(() => {})).mockResolvedValue('lista');
    const settled = vi.fn();
    void read(request).then(settled, settled);
    await vi.advanceTimersByTimeAsync(15_000);
    expect(settled).not.toHaveBeenCalled();
    Object.assign(AppState, { currentState: 'active' });
    for (const listener of [...listeners]) listener('active');
    await vi.advanceTimersByTimeAsync(0);
    expect(settled).toHaveBeenCalledExactlyOnceWith('lista');
    expect(listeners.size).toBe(0);
  } finally {
    await act(async () => root.unmount());
    Object.assign(AppState, { currentState: 'active' });
    spy.mockRestore();
    vi.useRealTimers();
  }
});
