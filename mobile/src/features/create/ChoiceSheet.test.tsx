// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const motion = vi.hoisted(() => ({ reduced: false }));
vi.mock('react-native-reanimated', async (original) => ({ ...await original<object>(), useReducedMotion: () => motion.reduced }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: () => null }));
const sheet = vi.hoisted(() => ({ dismissed: () => {} }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ onDismiss }: { onDismiss: () => void }) => { sheet.dismissed = onDismiss; return null; } }));
vi.mock('../../ui/AnchoredPanel', () => ({ AnchoredPanel: () => null }));
import { ChoiceSheet, SheetHoldContext, useLeave, type Leave } from './ChoiceSheet';

let root: Root;
let leave: Leave;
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

it('quem continua na folha desiste do fechamento marcado', () => {
  leave(700);
  leave.cancel();
  vi.advanceTimersByTime(5_000);
  expect(close).not.toHaveBeenCalled();
});

it('a folha segura a troca de tela desde que abre até terminar de descer', () => {
  const release = vi.fn();
  const hold = vi.fn(() => release);
  const show = (open: boolean) => act(() => root.render(createElement(SheetHoldContext.Provider, { value: hold },
    createElement(ChoiceSheet, { open, onClose: close, label: 'pasta', children: null }))));
  show(false);
  expect(hold).not.toHaveBeenCalled();
  show(true);
  show(false);
  expect(hold).toHaveBeenCalledOnce();
  expect(release).not.toHaveBeenCalled();
  act(() => sheet.dismissed());
  expect(release).toHaveBeenCalledOnce();
});
