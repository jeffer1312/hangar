// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '@hangar/core/src/paraglide/messages';

vi.mock('expo-router', () => ({ useIsFocused: () => true }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

import { WebhooksConnectAnimation } from './WebhooksConnectAnimation';

it('movimento reduzido mostra a ponte ativa com o 502 capturado e o reenvio 200 OK', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(WebhooksConnectAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(m.webhooks_field_name_ph());
    expect(text).toContain('pc--hook.conta.hangar.dev.br');
    expect(text).toContain(m.webhooks_inspector_replay_badge());
    expect(text).toContain('200');
    expect(text).toContain('502');
  } finally {
    act(() => root.unmount());
  }
});
