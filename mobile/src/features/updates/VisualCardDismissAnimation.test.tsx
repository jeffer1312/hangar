// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('expo-image', () => ({ Image: () => null }));
vi.mock('../../stores/servers', () => ({ useServers: Object.assign(() => null, { getState: () => ({ servers: [] }) }) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));

const { VisualCardDismissAnimation, frameAt } = await import('./VisualCardDismissAnimation');

it('movimento reduzido mostra o cartão com dispensar e a seção de telas preservada', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(VisualCardDismissAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.visual_card_title({ count: 2 }));
    expect(text).toContain(`${m.visual_section().toUpperCase()} · 2`);
    expect(container.querySelector(`button[aria-label="${m.visual_card_dismiss()}"]`)).not.toBeNull();
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro mostra o cartão, destaca o × e depois dispensa', () => {
  expect(frameAt(0.4)).toBe('shown');
  expect(frameAt(1.8)).toBe('pressing');
  expect(frameAt(3.0)).toBe('dismissed');
});
