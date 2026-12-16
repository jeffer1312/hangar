// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true, useRouter: () => ({ push: () => {} }) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../sessions/SessionRow', () => ({ SessionRow: () => null }));
vi.mock('../../stores/servers', () => ({ useServers: { getState: () => ({ setActive: () => {} }) } }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { LoginExpiringAnimation, frameAt } = await import('./LoginExpiringAnimation');

it('movimento reduzido para com a faixa da conta que vence em 3 h e o Fazer login à vista', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(LoginExpiringAnimation, { width: 340 })));
  try {
    expect(container.textContent).toContain(m.login_expiring_hours({ label: m.news_login_expiring_sample_account(), hours: 3 }));
    expect(container.textContent).toContain(m.login_expiring_action());
  } finally {
    act(() => root.unmount());
  }
});

it('a faixa surge sobre a lista e o botão é apertado depois', () => {
  expect([0.3, 2, 3.8, 5].map(frameAt)).toEqual([
    { shown: false, pressed: false },
    { shown: true, pressed: false },
    { shown: true, pressed: true },
    { shown: true, pressed: false },
  ]);
});
