// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../company/OrgPhoto', () => ({ PersonCircle: () => null }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

import { CompanyPhotosAnimation } from './CompanyPhotosAnimation';

it('movimento reduzido para com os três colegas, o papel e a presença de cada um', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(CompanyPhotosAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.news_demo_colleague());
    expect(text).toContain(m.news_demo_colleague_2());
    expect(text).toContain(m.news_demo_colleague_3());
    expect(text).toContain(`${m.company_role_admin()} · ${m.company_member_online()}`);
    expect(text).toContain(`${m.company_role_member()} · ${m.company_member_offline()}`);
  } finally {
    act(() => root.unmount());
  }
});
