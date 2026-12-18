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
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 300);

import * as m from '@hangar/core/src/paraglide/messages';
import { anchorNode } from '../tour/anchors';
import { RemoteIntegrationsAnimation, frameAt } from './RemoteIntegrationsAnimation';

it('movimento reduzido para na cópia chegada, com o Gmail do notebook disponível aqui e sem a dica do tour', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(RemoteIntegrationsAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.integrations_remote_heading());
    expect(text).toContain('notebook');
    expect(text).toContain(m.integrations_remote_available());
    expect(text).toContain(m.integrations_remote_copy_here());
    expect(text).toContain(m.integrations_copy_result_copied({ machine: m.integrations_this_machine() }));
    expect(anchorNode('settings-integrations-remote')).toBeFalsy();
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro copia e mostra a cópia chegada até recomeçar', () => {
  expect(frameAt(0.5)).toEqual({ copying: false, done: false });
  expect(frameAt(2)).toEqual({ copying: true, done: false });
  expect(frameAt(4)).toEqual({ copying: false, done: true });
});
