// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { ResourceCatalogAnimation } from './resource-catalog-animation';

vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('react-native-reanimated', async original => ({
  ...await original<typeof import('react-native-reanimated')>(), useReducedMotion: () => false,
}));

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it('anima o cartão visível, conserva o quadro parado fora da tela e retoma quando volta', () => {
  vi.useFakeTimers();
  const container = document.createElement('div');
  const root = createRoot(container);
  let top = 0;
  const original = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'measureInWindow');
  Object.defineProperty(HTMLElement.prototype, 'measureInWindow', { configurable: true,
    value: (cb: (x: number, y: number, w: number, h: number) => void) => cb(0, top, 340, 155) });
  try {
    act(() => root.render(createElement(ResourceCatalogAnimation, { width: 340 })));
    expect(container.textContent).toContain('hangar-preview');
    act(() => { vi.advanceTimersByTime(3100); });
    expect(container.textContent).toContain('sessions');
    top = -200;
    act(() => { vi.advanceTimersByTime(500); });
    act(() => { vi.advanceTimersByTime(3100); });
    expect(container.textContent).toContain('sessions');
    top = 0;
    act(() => { vi.advanceTimersByTime(500); });
    expect(container.textContent).toContain('hangar-preview');
  } finally {
    act(() => root.unmount());
    if (original) Object.defineProperty(HTMLElement.prototype, 'measureInWindow', original);
    else Reflect.deleteProperty(HTMLElement.prototype, 'measureInWindow');
    vi.useRealTimers();
  }
});
