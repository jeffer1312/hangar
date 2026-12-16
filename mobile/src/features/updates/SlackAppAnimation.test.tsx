// @vitest-environment happy-dom
import React, { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: React.ReactNode }) => children }));
// As linhas reais das Integrações trazem copiar e aviso; a miniatura não usa nenhum dos dois.
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn(async () => true) }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: React.ReactNode }) => children }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 330);

import * as m from '@hangar/core/src/paraglide/messages';
import { SlackAppAnimation } from './SlackAppAnimation';
import { frameAt } from './OneClickIntegrationAnimation';

it('movimento reduzido para no Slack já conectado, com o time e o usuário da conta', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(SlackAppAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.integrations_configured_heading());
    expect(text).toContain(m.news_demo_slack_account());
    expect(text).toContain(m.integrations_status_ready());
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro toca o Slack, abre a folha com Conectar e mostra a conta conectada', () => {
  expect(frameAt(0.5)).toEqual({ tapped: false, sheet: false, pressed: false, done: false });
  expect(frameAt(1.2)).toEqual({ tapped: true, sheet: false, pressed: false, done: false });
  expect(frameAt(2)).toEqual({ tapped: false, sheet: true, pressed: false, done: false });
  expect(frameAt(3)).toEqual({ tapped: false, sheet: true, pressed: true, done: false });
  expect(frameAt(5)).toEqual({ tapped: false, sheet: false, pressed: false, done: true });
});
