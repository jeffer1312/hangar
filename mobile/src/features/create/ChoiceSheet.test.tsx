// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const motion = vi.hoisted(() => ({ reduced: false }));
vi.mock('react-native-reanimated', async (original) => ({ ...await original<object>(), useReducedMotion: () => motion.reduced }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: () => null }));
vi.mock('../../ui/AnchoredPanel', () => ({ AnchoredPanel: () => null }));
import { useLeave } from './ChoiceSheet';

let root: Root;
let leave: (afterMs: number) => void;
const close = vi.fn();
function Host({ open }: { open: boolean }) {
  leave = useLeave(open, close);
  return null;
}
const render = (open: boolean) => act(() => root.render(createElement(Host, { open })));

beforeEach(() => {
  vi.useFakeTimers();
  motion.reduced = false;
  close.mockReset();
  root = createRoot(document.createElement('div'));
  render(true);
});
afterEach(() => {
  act(() => root.unmount());
  vi.useRealTimers();
});

it('fecha só depois da animação, e outra escolha no meio recomeça a espera', () => {
  leave(700);
  vi.advanceTimersByTime(600);
  leave(700);
  vi.advanceTimersByTime(600);
  expect(close).not.toHaveBeenCalled();
  vi.advanceTimersByTime(100);
  expect(close).toHaveBeenCalledOnce();
});

it('com movimento reduzido fecha na hora', () => {
  motion.reduced = true;
  render(true);
  leave(700);
  expect(close).toHaveBeenCalledOnce();
});

it('tocar fora antes disso cancela: a folha reaberta não se fecha sozinha', () => {
  leave(700);
  render(false);
  render(true);
  vi.advanceTimersByTime(5_000);
  expect(close).not.toHaveBeenCalled();
});
