// @vitest-environment happy-dom
import React, { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: React.ReactNode }) => children }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

import * as m from '@hangar/core/src/paraglide/messages';
import { AgentMcpsAnimation, frameAt } from './AgentMcpsAnimation';

it('movimento reduzido para no formulário preenchido com a chave vazia pedindo para digitar de novo', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(AgentMcpsAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.integrations_found_heading());
    expect(text).toContain(m.integrations_found_added_short());
    expect(text).toContain('REA_TOKEN');
    expect(text).toContain(m.integrations_found_enter_again());
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro toca o rea, abre o formulário e volta à lista', () => {
  expect(frameAt(0.5)).toEqual({ tapped: false, form: false });
  expect(frameAt(1.3)).toEqual({ tapped: true, form: false });
  expect(frameAt(3)).toEqual({ tapped: false, form: true });
  expect(frameAt(6)).toEqual({ tapped: false, form: false });
});
