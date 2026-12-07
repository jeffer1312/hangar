// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/ProviderGlyph', () => ({ ProviderGlyph: () => null }));
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 200);

const { LimitSwitchAnimation, stepAt } = await import('./LimitSwitchAnimation');

it('movimento reduzido mostra o desfecho com a ordem dos agentes e o divisor de troca de contexto', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(LimitSwitchAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.limit_switch_order_title());
    expect(text).toContain(m.handoff_divider());
    expect(text).toContain(m.news_limit_switch_same_session());
    expect(text).not.toContain(m.news_limit_switch_limit_hit());
  } finally {
    act(() => root.unmount());
  }
});

it('o roteiro passa pelo limite, pela troca em ordem e pela continuação na mesma sessão', () => {
  expect(stepAt(0.4)).toBe('limit');
  expect(stepAt(2.2)).toBe('routing');
  expect(stepAt(4.6)).toBe('continued');
});
