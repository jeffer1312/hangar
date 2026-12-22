// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { nightDuration } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useRouter: () => ({ push: vi.fn() }) }));
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('sonner-native', () => ({ toast: Object.assign(vi.fn(), { error: vi.fn(), success: vi.fn() }), Toaster: () => null }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../stores/servers', () => ({ useServers: { getState: () => ({ servers: [] }) } }));
vi.mock('react-native-gesture-handler', () => {
  const chain: unknown = new Proxy({}, { get: () => () => chain });
  return { Gesture: { Pan: () => chain }, GestureDetector: ({ children }: { children: ReactNode }) => children };
});
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

import { NightModeAnimation } from './NightModeAnimation';

it('movimento reduzido mostra o desfecho: o que falta até as 6 h e a faixa com o Desligar', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(NightModeAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(nightDuration((6 * 60 + 20) * 60));
    expect(text).toContain(m.night_until_long({ time: '|' }).split('|')[0].trim());
    expect(text).toContain(m.night_turn_off());
  } finally {
    act(() => root.unmount());
  }
});
