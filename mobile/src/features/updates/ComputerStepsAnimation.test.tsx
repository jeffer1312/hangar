// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

const ui = vi.hoisted(() => ({ reduced: false }));
vi.mock('react-native-reanimated', async (original) => ({ ...await original<typeof import('react-native-reanimated')>(), useReducedMotion: () => ui.reduced }));
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../chat/UserBubble', () => ({ UserBubble: () => null }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 330);

const { ComputerStepsAnimation } = await import('./ComputerStepsAnimation');

it('as etapas entram uma a uma e o cartão se recolhe no fim; com movimento reduzido fica aberto', () => {
  vi.useFakeTimers();
  const container = document.createElement('div');
  const root = createRoot(container);
  const text = () => container.textContent ?? '';
  try {
    ui.reduced = false;
    act(() => root.render(createElement(ComputerStepsAnimation, { width: 340 })));
    act(() => { vi.advanceTimersByTime(1300); });
    expect(text()).toContain(m.computer_did_window());
    expect(text()).not.toContain(m.news_computer_steps_field());
    act(() => { vi.advanceTimersByTime(3000); });
    expect(text()).toContain(m.news_computer_steps_field());
    act(() => { vi.advanceTimersByTime(700); });
    expect(text()).toContain(m.computer_run_actions({ n: 4 }));
    expect(text()).not.toContain(m.news_computer_steps_field());
    ui.reduced = true;
    act(() => root.render(createElement(ComputerStepsAnimation, { width: 341 })));
    expect(text()).toContain(m.news_computer_steps_field());
  } finally {
    act(() => root.unmount());
    vi.useRealTimers();
  }
});
