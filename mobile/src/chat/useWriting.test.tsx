// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { Keyboard } from 'react-native';
import { expect, it, vi } from 'vitest';
import { useWriting } from './useFieldMentions';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('as sugestões saem com o teclado e voltam com ele no mesmo campo; perder o foco só as fecha quando outro campo fica com o teclado', () => {
  vi.useFakeTimers();
  const listeners: Record<string, () => void> = {};
  vi.spyOn(Keyboard, 'addListener').mockImplementation(((event: string, run: () => void) => {
    listeners[event] = run;
    return { remove: () => { delete listeners[event]; } };
  }) as never);
  const visible = vi.spyOn(Keyboard, 'isVisible').mockReturnValue(true);
  let state!: ReturnType<typeof useWriting>;
  const Field = () => { state = useWriting(); return null; };
  const root = createRoot(document.createElement('div'));
  act(() => root.render(createElement(Field)));
  expect(state[0]).toBe(false);
  act(() => state[1](true));
  expect(state[0]).toBe(true);
  act(() => listeners.keyboardDidHide());
  expect(state[0]).toBe(false);
  act(() => listeners.keyboardDidShow());
  expect(state[0]).toBe(true);
  act(() => state[1](false));
  expect(state[0]).toBe(true);
  act(() => state[1](true));
  act(() => vi.runAllTimers());
  expect(state[0]).toBe(true);
  visible.mockReturnValue(false);
  act(() => state[1](false));
  act(() => vi.runAllTimers());
  expect(state[0]).toBe(true);
  visible.mockReturnValue(true);
  act(() => state[1](false));
  act(() => vi.runAllTimers());
  expect(state[0]).toBe(false);
  act(() => root.unmount());
  vi.useRealTimers();
  vi.restoreAllMocks();
});
