import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ServerBucket } from '@hangar/core';
import {
  hasFirstSessionsSettled,
  scheduleAfterFirstSessions,
  STARTUP_DEFER_FALLBACK_MS,
  STARTUP_POST_PAINT_MS,
} from './startupDeferral';

function bucket(id: string, loaded: boolean, error: string | null = null): ServerBucket {
  return {
    server: { id, label: id, baseUrl: `https://${id}.test`, token: 'tok' },
    sessions: [],
    error,
    loaded,
    keyringLocked: false,
  };
}

afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe('startupDeferral', () => {
  it('ignora snapshot de boot (`loaded: false`) e só libera quando a primeira lista viva assenta', () => {
    expect(hasFirstSessionsSettled(undefined, 'a')).toBe(false);
    expect(hasFirstSessionsSettled([bucket('a', false, null)], 'a')).toBe(false);
    expect(hasFirstSessionsSettled([bucket('a', true, null)], 'a')).toBe(true);
    expect(hasFirstSessionsSettled([bucket('a', false, 'offline')], 'a')).toBe(true);
    expect(hasFirstSessionsSettled([bucket('b', true, null)], 'a')).toBe(true);
    expect(hasFirstSessionsSettled([bucket('a', false, null), bucket('b', true, null)], 'a')).toBe(true);
  });

  it('aguarda a primeira lista viva e a folga pós-pintura antes de disparar o trabalho adiado', () => {
    vi.useFakeTimers();
    let state: { byServer: ServerBucket[] } = { byServer: [bucket('a', false)] };
    const listeners = new Set<(s: { byServer?: readonly ServerBucket[] }) => void>();
    const onReady = vi.fn();

    const cancel = scheduleAfterFirstSessions({
      getState: () => state,
      subscribe: (fn) => {
        listeners.add(fn);
        return () => listeners.delete(fn);
      },
      getActiveId: () => 'a',
      onReady,
    });

    vi.advanceTimersByTime(500);
    expect(onReady).not.toHaveBeenCalled();

    state = { byServer: [bucket('a', true)] };
    listeners.forEach((fn) => fn(state));
    expect(onReady).not.toHaveBeenCalled();

    vi.advanceTimersByTime(STARTUP_POST_PAINT_MS - 1);
    expect(onReady).not.toHaveBeenCalled();

    vi.advanceTimersByTime(1);
    expect(onReady).toHaveBeenCalledOnce();

    vi.advanceTimersByTime(STARTUP_DEFER_FALLBACK_MS);
    expect(onReady).toHaveBeenCalledOnce();
    cancel();
  });

  it('libera pelo prazo de segurança se nenhuma lista viva chegar a tempo', () => {
    vi.useFakeTimers();
    const onReady = vi.fn();

    const cancel = scheduleAfterFirstSessions({
      getState: () => ({ byServer: [] }),
      subscribe: () => () => {},
      getActiveId: () => 'a',
      onReady,
    });

    vi.advanceTimersByTime(STARTUP_DEFER_FALLBACK_MS - 1);
    expect(onReady).not.toHaveBeenCalled();

    vi.advanceTimersByTime(1);
    expect(onReady).toHaveBeenCalledOnce();
    cancel();
  });

  it('cancela timers e inscrições ao desmontar antes da liberação', () => {
    vi.useFakeTimers();
    const onReady = vi.fn();
    const unsubscribe = vi.fn();

    const cancel = scheduleAfterFirstSessions({
      getState: () => ({ byServer: [] }),
      subscribe: () => unsubscribe,
      getActiveId: () => 'a',
      onReady,
    });

    cancel();
    expect(unsubscribe).toHaveBeenCalledOnce();
    vi.advanceTimersByTime(STARTUP_DEFER_FALLBACK_MS * 2);
    expect(onReady).not.toHaveBeenCalled();
  });
});
