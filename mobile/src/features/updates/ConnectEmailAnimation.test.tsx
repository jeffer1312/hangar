// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { overwriteGetLocale } from '@hangar/core/src/paraglide/runtime';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
// As peças da folha das máquinas carregam módulos nativos que o teste não roda.
vi.mock('../../ui/Sheet', () => ({ Sheet: () => null }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: () => null }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);
overwriteGetLocale(() => 'pt');

import { ConnectEmailAnimation, frameAt } from './ConnectEmailAnimation';

it('movimento reduzido para no e-mail confirmado da conta', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(ConnectEmailAnimation, { width: 340 })));
  try {
    expect(container.textContent).toContain(m.news_email_sample_address());
    expect(container.textContent).toContain(m.connect_email_confirmed());
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro abre o aviso, digita o e-mail, manda o código e confirma', () => {
  expect(frameAt(0.5, 'a@b.co').phase).toBe('banner');
  expect(frameAt(1.5, 'a@b.co')).toMatchObject({ phase: 'form', email: 'a@', password: false, busy: false });
  expect(frameAt(2.8, 'a@b.co')).toMatchObject({ phase: 'form', email: 'a@b.co', password: true, busy: true });
  expect(frameAt(3.2, 'a@b.co')).toMatchObject({ phase: 'code', code: '', busy: false });
  expect(frameAt(3.85, 'a@b.co').code).toBe('482913');
  expect(frameAt(4.2, 'a@b.co').busy).toBe(true);
  expect(frameAt(5, 'a@b.co')).toMatchObject({ phase: 'done', busy: false });
});
