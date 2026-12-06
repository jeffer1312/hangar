// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, test, vi } from 'vitest';
import type { AggSession } from '@hangar/core';
import * as m from '../../paraglide/messages';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const nav = vi.hoisted(() => ({ replace: vi.fn() }));
const servers = vi.hoisted(() => [
  { id: 'pc', label: 'PC', baseUrl: 'http://pc.test:8765', token: 't1' },
  { id: 'nb-app', label: 'Notebook', baseUrl: 'http://nb.test:8765', token: 't2', lan: { url: 'http://10.0.0.2:8765', id: 'nb' } },
]);
vi.mock('expo-router', () => ({ useRouter: () => nav }));
vi.mock('../../stores/servers', () => ({ useServers: Object.assign((pick: (s: { servers: typeof servers }) => unknown) => pick({ servers }),
  { getState: () => ({ servers }) }) }));
vi.mock('../../stores/sessions', () => ({ useSessions: (pick: (s: { tags: Record<string, never> }) => unknown) => pick({ tags: {} }) }));

import { MachineMoveBand, useFollowMachineMove } from './MachineMoveBand';

const row = (phase: string | null, extra: Partial<AggSession> = {}): AggSession => ({
  serverId: 'pc', serverLabel: 'PC', serverColor: '#000', name: 'api', state: 'idle',
  handoff: phase ? { state: 'running', provider: 'claude', account: '', machine: 'nb', move_id: 'mv1', move_phase: phase as never } : null, ...extra,
} as AggSession);

function Follow({ value }: { value: AggSession | null }) {
  useFollowMachineMove('api', value);
  return null;
}

const settle = () => act(async () => { for (let i = 0; i < 6; i++) await Promise.resolve(); });

test('a conversa segue para a outra máquina só depois de a origem entrar no fechamento', async () => {
  const root = createRoot(document.createElement('div'));
  const show = async (value: AggSession | null) => { await act(async () => { root.render(createElement(Follow, { value })); }); await settle(); };
  await show(row('opening'));
  await show(null);
  expect(nav.replace).not.toHaveBeenCalled();
  await show(row('closing_source'));
  expect(nav.replace).not.toHaveBeenCalled();
  await show(null);
  expect(nav.replace).toHaveBeenCalledExactlyOnceWith('/s/nb-app/api');
  await act(async () => { root.unmount(); });
});

test('a faixa diz a fase e oferece cancelar só na espera do turno', async () => {
  const container = document.createElement('div');
  const root = createRoot(container);
  await act(async () => { root.render(createElement(MachineMoveBand, { row: row('waiting_idle') })); });
  expect(container.textContent).toContain(m.machine_move_line({ machine: 'Notebook', phase: m.machine_move_phase_waiting() }));
  expect(container.textContent).toContain(m.machine_move_cancel());
  await act(async () => { root.render(createElement(MachineMoveBand, { row: row('sent') })); });
  expect(container.textContent).not.toContain(m.machine_move_cancel());
  await act(async () => { root.unmount(); });
});
