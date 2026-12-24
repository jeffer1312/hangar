// @vitest-environment happy-dom
import { act, createElement, type ReactElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import type { NightFinished, NightWaiting } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';

vi.mock('sonner-native', () => ({ toast: Object.assign(vi.fn(), { error: vi.fn(), success: vi.fn() }), Toaster: () => null }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('expo-router', () => ({ router: { push: vi.fn() } }));
vi.mock('../../stores/sessions', () => {
  const state = { byServer: [{ server: { id: 'a' }, loaded: true, error: null, sessions: [{ name: 'voz', description: 'Deixa a voz mais natural' }] }], retain: () => () => {} };
  return { useSessions: Object.assign((select: (value: typeof state) => unknown) => select(state), { getState: () => state }) };
});
vi.mock('../worktrees/worktreeUi', () => ({ openSession: vi.fn() }));
vi.mock('../../stores/servers', () => {
  const state = { servers: [] };
  return { useServers: Object.assign((select: (value: typeof state) => unknown) => select(state), { getState: () => state }) };
});
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

import { NightFinishedCard, NightWaitingGroups } from './NightItems';

function textOf(element: ReactElement): string {
  const container = document.createElement('div');
  const root = createRoot(container);
  act(() => root.render(element));
  const text = container.textContent ?? '';
  act(() => root.unmount());
  return text;
}
const shown = (more: Partial<NightFinished>) =>
  textOf(createElement(NightFinishedCard, { item: { serverId: 'a', key: '', session: 'trabalho', summary: '', pr: null, pr_unchecked: false, ...more }, many: false }));
const waiting = (id: string, session: string, more: Partial<NightWaiting> = {}) =>
  ({ serverId: 'a', id, key: '', session, kind: 'delete' as const, detail: 'rm x', pr: null, at: 1, resolved: false, ...more });
const times = (text: string, part: string) => text.split(part).length - 1;

it('a sessão aparece uma vez, com a descrição dela e um Autorizar por pedido', () => {
  const text = textOf(createElement(NightWaitingGroups, { night: 'n', many: false, items: [waiting('1', 'voz'), waiting('2', 'voz', { target: 'AGENTS.md' })] }));
  expect([times(text, 'Deixa a voz mais natural'), times(text, m.night_authorize())]).toEqual([1, 2]);
  expect(text).toContain('AGENTS.md');
});

it('a sessão fechada não oferece Autorizar', () => {
  const text = textOf(createElement(NightWaitingGroups, { night: 'n', many: false, items: [waiting('1', 'sumida')] }));
  expect(text).toContain(m.night_session_closed());
  expect(text).not.toContain(m.night_authorize());
});

it('o PR que não deu para conferir é dito; sessão sem PR não diz nada', () => {
  expect(shown({ pr_unchecked: true })).toContain(m.night_pr_unchecked());
  expect(shown({})).not.toContain(m.night_pr_unchecked());
});
