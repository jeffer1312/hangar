// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import type { NightFinished } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

vi.mock('sonner-native', () => ({ toast: Object.assign(vi.fn(), { error: vi.fn(), success: vi.fn() }), Toaster: () => null }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../worktrees/worktreeUi', () => ({ openSession: vi.fn() }));
vi.mock('../../stores/servers', () => {
  const state = { servers: [] };
  return { useServers: Object.assign((select: (value: typeof state) => unknown) => select(state), { getState: () => state }) };
});
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

import { NightFinishedCard } from './NightItems';

function shown(more: Partial<NightFinished>): string {
  const container = document.createElement('div');
  const root = createRoot(container);
  const item = { serverId: 'a', key: '', session: 'trabalho', summary: '', pr: null, pr_unchecked: false, ...more };
  act(() => root.render(createElement(NightFinishedCard, { item, many: false })));
  const text = container.textContent ?? '';
  act(() => root.unmount());
  return text;
}

it('o PR que não deu para conferir é dito; sessão sem PR não diz nada', () => {
  expect(shown({ pr_unchecked: true })).toContain(m.night_pr_unchecked());
  expect(shown({})).not.toContain(m.night_pr_unchecked());
});
