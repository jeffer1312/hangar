// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { VoiceOrbAnimation } from './VoiceOrbAnimation';

vi.mock('expo-router', () => ({ useIsFocused: () => true }));
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// O mock padrão do reanimated responde movimento reduzido: o quadro parado é o do pedido feito.
it('para no pedido feito', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(VoiceOrbAnimation, { width: 340 })));
  try {
    expect(container.querySelector('[testid="voice-orb-ok"]')).not.toBeNull();
    expect(container.textContent).toBe(m.news_voice_providers_done());
  } finally {
    act(() => root.unmount());
  }
});
