import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { screenRemoved } from './uiRuntime';

const gc = vi.fn();
beforeEach(() => { vi.useFakeTimers(); vi.stubGlobal('gc', gc); });
afterEach(() => { vi.unstubAllGlobals(); vi.useRealTimers(); });

test('several screens closing in a row free the UI thread memory once, after the transition', () => {
  screenRemoved();
  vi.advanceTimersByTime(400);
  screenRemoved();
  expect(gc).not.toHaveBeenCalled();
  vi.advanceTimersByTime(5000);
  expect(gc).toHaveBeenCalledTimes(1);
});
