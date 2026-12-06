// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import * as m from '../../paraglide/messages';

// O mock padrão do reanimated já responde movimento reduzido.
vi.mock('expo-router', () => ({ useIsFocused: () => true, router: { push: vi.fn() } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: () => null }));
vi.mock('../pair/PairInviteSheet', () => ({ LevelChoice: () => null }));
vi.mock('../../ui/notify', () => ({ notify: vi.fn() }));
vi.mock('../../ui/Toast', () => ({ toast: { erro: vi.fn(), notice: vi.fn() } }));
vi.mock('../../stores/sessions', () => ({ useSessions: Object.assign(() => null, { getState: () => ({ rows: [] }), subscribe: () => () => {} }) }));
vi.mock('../../stores/servers', () => ({ useServers: Object.assign(() => null, { getState: () => ({ servers: [] }) }) }));
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
(HTMLElement.prototype as HTMLElement & { measureInWindow?: unknown }).measureInWindow =
  (done: (x: number, y: number, w: number, h: number) => void) => done(0, 0, 340, 400);

import { PairAccessLevelAnimation } from './PairAccessLevelAnimation';

it('movimento reduzido para com o selo em Ver e mandar recado e o pedido de acesso completo à espera', () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(createElement(PairAccessLevelAnimation, { width: 340 })));
  try {
    const text = container.textContent ?? '';
    expect(text).toContain(`ana · ${m.pair_level_view()}`);
    expect(text).toContain(m.pair_access_request_title({ dono: 'ana' }));
    expect(text).toContain(m.pair_access_allow());
    expect(text).toContain(m.pair_access_decline());
  } finally {
    act(() => root.unmount());
  }
});
