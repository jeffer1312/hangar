// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';
import { ShareIntoAnimation } from './ShareIntoAnimation';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../sessions/SessionRow', () => ({ SessionRow: ({ session }: { session: { name: string } }) => createElement('span', null, session.name) }));

// O mock padrão do reanimated responde movimento reduzido: o quadro parado é o último.
it('para na conversa aberta, com o arquivo e a mensagem no campo', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(ShareIntoAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.news_linked_sample_parent());
    expect(text).toContain(m.news_share_into_file());
    expect(text).toContain(m.news_share_into_text());
    expect(text).not.toContain(m.share_in_title());
  } finally {
    act(() => root.unmount());
  }
});
