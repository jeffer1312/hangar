// @vitest-environment happy-dom
import { act, createElement, useContext } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { Elapsed, nextElapsedTickMs } from './rowParts';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe('nextElapsedTickMs', () => {
  it('quantiza em 1 s abaixo de 1 min e em 1 min a partir de 1 min (inclusive acima de 1 h)', () => {
    expect(nextElapsedTickMs(0)).toBe(1_000);
    expect(nextElapsedTickMs(250)).toBe(750);
    expect(nextElapsedTickMs(59_000)).toBe(1_000);
    expect(nextElapsedTickMs(59_800)).toBe(200);
    expect(nextElapsedTickMs(60_000)).toBe(60_000);
    expect(nextElapsedTickMs(75_000)).toBe(45_000);
    expect(nextElapsedTickMs(3_600_000)).toBe(60_000);
    expect(nextElapsedTickMs(3_615_000)).toBe(45_000);
    expect(nextElapsedTickMs(-400)).toBe(400);
    expect(nextElapsedTickMs(Number.NaN)).toBe(60_000);
  });
});

describe('Elapsed', () => {
  it('atualiza a cada segundo abaixo de 1 min e só uma vez por minuto após 1 min e 1 h', async () => {
    vi.useFakeTimers();
    const start = new Date('2026-12-10T12:00:00.000Z').getTime();
    vi.setSystemTime(start);

    const host = document.createElement('div');
    const root = createRoot(host);
    let renders = 0;

    function Observed({ at, paused }: { at: number; paused: boolean }) {
      const isPaused = useContext(WorkingMarkPaused);
      void isPaused;
      return createElement(
        WorkingMarkPaused.Provider,
        { value: paused },
        createElement(CountedElapsed, { at }),
      );
    }

    function CountedElapsed({ at }: { at: number }) {
      renders += 1;
      return createElement(Elapsed, { at, color: '#888', style: {} });
    }

    try {
      // Começa em 58 s: deve mudar em 59 s e em 1 min, e depois não re-renderizar por 59 s.
      const at = start - 58_000;
      await act(async () => root.render(createElement(Observed, { at, paused: false })));
      expect(host.textContent).toBe('58 s');

      await act(async () => { vi.advanceTimersByTime(1_000); });
      expect(host.textContent).toBe('59 s');

      await act(async () => { vi.advanceTimersByTime(1_000); });
      expect(host.textContent).toBe('1 min');

      // Entre 1 min e 1 min 59 s nenhum timer deve disparar (zero ticks).
      const setTimeoutSpy = vi.spyOn(globalThis, 'setTimeout');
      await act(async () => { vi.advanceTimersByTime(59_000); });
      expect(host.textContent).toBe('1 min');
      expect(setTimeoutSpy).not.toHaveBeenCalled();

      await act(async () => { vi.advanceTimersByTime(1_000); });
      expect(host.textContent).toBe('2 min');
      expect(setTimeoutSpy).toHaveBeenCalledTimes(1);
      setTimeoutSpy.mockRestore();

      // Acima de 1 h (`1 h 0 min` -> `1 h 1 min`): também quantizado em 60 s.
      const hourAgo = Date.now() - 3_600_000;
      await act(async () => root.render(createElement(Observed, { at: hourAgo, paused: false })));
      expect(host.textContent).toBe('1 h 0 min');

      const hourSpy = vi.spyOn(globalThis, 'setTimeout');
      await act(async () => { vi.advanceTimersByTime(59_000); });
      expect(host.textContent).toBe('1 h 0 min');
      expect(hourSpy).not.toHaveBeenCalled();

      await act(async () => { vi.advanceTimersByTime(1_000); });
      expect(host.textContent).toBe('1 h 1 min');
      hourSpy.mockRestore();

      // Pausado (WorkingMarkPaused = true): não agenda nem dispara ticks, e sincroniza ao retomar.
      const pauseSpy = vi.spyOn(globalThis, 'setTimeout');
      await act(async () => root.render(createElement(Observed, { at: hourAgo, paused: true })));
      await act(async () => { vi.advanceTimersByTime(120_000); });
      expect(host.textContent).toBe('1 h 1 min');
      expect(pauseSpy).not.toHaveBeenCalled();
      pauseSpy.mockRestore();

      await act(async () => root.render(createElement(Observed, { at: hourAgo, paused: false })));
      expect(host.textContent).toBe('1 h 3 min');
      expect(renders).toBeGreaterThan(0);
    } finally {
      act(() => root.unmount());
    }
  });
});
