// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { AssistantLookAnimation } from './AssistantLookAnimation';

vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// O mock padrão do reanimated responde movimento reduzido: o quadro parado é o do fim.
it('mostra a orbe, o balão e as duas peças com os componentes da tela', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(AssistantLookAnimation, { width: 340 })));
  try {
    expect(container.querySelector('[testid="voice-orb-idle"]')).not.toBeNull();
    for (const text of [m.assistant_board_waits_one(), m.assistant_board_needs_you(), m.assistant_board_to_open(), m.news_assistant_look_question(), m.news_assistant_look_page()]) {
      expect(container.textContent).toContain(text);
    }
  } finally {
    act(() => root.unmount());
  }
});
