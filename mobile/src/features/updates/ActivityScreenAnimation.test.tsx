// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

import { ActivityScreenAnimation } from './ActivityScreenAnimation';

it('movimento reduzido mostra o desfecho: um trabalhando e o outro em Terminados', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(ActivityScreenAnimation, { width: 340 })));
  try {
    const sections = [...container.querySelectorAll('[role="header"]')].map((header) => header.parentElement!.parentElement!.textContent ?? '');
    expect(sections).toHaveLength(2);
    expect(sections[0]).toContain(m.news_codex_agent_task());
    expect(sections[1]).toContain(m.news_codex_agent_explore());
  } finally {
    act(() => root.unmount());
  }
});
