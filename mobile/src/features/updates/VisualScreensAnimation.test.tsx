// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: vi.fn(), ok: vi.fn() } }));
vi.mock('../../stores/servers', () => ({ useServers: () => null }));
vi.mock('@react-native-community/slider', () => ({ default: () => null }));
vi.mock('react-native-gesture-handler', () => {
  const chain: unknown = new Proxy({}, { get: () => () => chain });
  return {
    Gesture: { Pan: () => chain, Pinch: () => chain, Tap: () => chain, Race: () => chain, Simultaneous: () => chain },
    GestureDetector: ({ children }: { children: ReactNode }) => children,
    GestureHandlerRootView: ({ children }: { children: ReactNode }) => children,
    ScrollView: ({ children }: { children: ReactNode }) => children,
  };
});
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O palco no DOM do teste é uma div: a medida da tela vem daqui, sempre visível.
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

import { VisualScreensAnimation } from './VisualScreensAnimation';

it('movimento reduzido para no Arrastar, com os quatro modos e o antes e depois à vista', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(VisualScreensAnimation, { width: 340 })));
  try {
    expect(container.querySelector(`[role="radio"][aria-label="${m.visual_mode_swipe()}"]`)).not.toBeNull();
    const text = container.textContent ?? '';
    for (const mode of [m.visual_mode_side(), m.visual_mode_onion(), m.visual_mode_diff()]) expect(text).toContain(mode);
    expect(text).toContain(m.work_review_before());
    expect(text).toContain(m.work_review_after());
  } finally {
    act(() => root.unmount());
  }
});
