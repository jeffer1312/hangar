// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import type { AggSession } from '@hangar/core';

// Os stores reais puxam módulos nativos; o hook, o mapa de nomes e a marcação são os do app.
const stores = vi.hoisted(() => ({ rows: [] as unknown[] }));
vi.mock('../../stores/aparencia', async () => { const { create } = await import('zustand'); return { useAparencia: create(() => ({ hideChildSessions: true })) }; });
vi.mock('../../stores/sessions', async () => { const { create } = await import('zustand'); return { useSessions: create(() => ({ rows: stores.rows })) }; });
vi.mock('../../stores/servers', async () => { const { create } = await import('zustand'); return { useServers: create(() => ({ servers: [{ id: 's', label: 'casa' }] })) }; });

import { useSessions } from '../../stores/sessions';
import { useListedRows } from './useListedRows';
import { isHiddenRow } from './sessionSections';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const row = (name: string, extra: Partial<AggSession> = {}) => ({ serverId: 's', name, state: 'idle', ...extra }) as AggSession;

// A lista do Início e a gaveta ficam montadas juntas: cada uma lê as linhas pelo próprio hook.
it('two lists on screen both hide the children without redrawing each other forever', async () => {
  useSessions.setState({ rows: [row('mae'), row('filha', { linked_by: 'mae' })] });
  const List = () => createElement('p', null, useListedRows().filter((r) => !isHiddenRow(r)).map((r) => r.name).join(','));
  const container = document.createElement('div');
  const root = createRoot(container);
  await act(async () => root.render([createElement(List, { key: 1 }), createElement(List, { key: 2 })]));
  expect([...container.querySelectorAll('p')].map((p) => p.textContent)).toEqual(['mae', 'mae']);
  await act(async () => root.unmount());
});
