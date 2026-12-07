// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/HangarMark', () => ({ HangarMark: () => null }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

import { CompanyInvitesBarAnimation } from './CompanyInvitesBarAnimation';

it('movimento reduzido para com o aviso do convite na tela e o número vermelho no ícone', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(CompanyInvitesBarAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.company_invite_toast_title());
    expect(text).toContain(m.company_invite_toast_open());
    expect(container.querySelector('[testid="company-invites-count"]')?.textContent).toBe('1');
  } finally {
    act(() => root.unmount());
  }
});
