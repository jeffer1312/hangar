// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { VIEW_IDLE_MS, watchAttention } from './viewing';

let focused = true;
beforeEach(() => { vi.useFakeTimers(); focused = true; vi.spyOn(document, 'hasFocus').mockImplementation(() => focused); });
afterEach(() => { vi.restoreAllMocks(); vi.useRealTimers(); });

it('a aba esquecida aberta deixa de contar, e o uso a traz de volta', () => {
  const show = vi.fn();
  const stop = watchAttention(show);
  expect(show).toHaveBeenLastCalledWith(true);
  vi.advanceTimersByTime(VIEW_IDLE_MS);
  expect(show).toHaveBeenLastCalledWith(false);
  window.dispatchEvent(new Event('keydown'));
  expect(show).toHaveBeenLastCalledWith(true);
  stop();
  expect(show).toHaveBeenLastCalledWith(false);
});

it('a janela sem foco não conta', () => {
  const show = vi.fn();
  const stop = watchAttention(show);
  focused = false;
  window.dispatchEvent(new Event('blur'));
  expect(show).toHaveBeenLastCalledWith(false);
  focused = true;
  window.dispatchEvent(new Event('focus'));
  expect(show, 'o foco de volta em menos de um segundo traz a conversa de volta').toHaveBeenLastCalledWith(true);
  stop();
});
