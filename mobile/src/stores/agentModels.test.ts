// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { AgentModels, Server } from '@hangar/core';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const read = vi.hoisted(() => vi.fn<(server: Server, waitMs?: number) => Promise<AgentModels | null>>());
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(), getAgentModels: read }));

import { ensureAgentModels, useAgentModels, useAgentModelsStore } from './agentModels';

const server: Server = { id: 's1', label: 'casa', baseUrl: 'http://casa.test', token: 'fixture' };
const whole: AgentModels = { agents: [], loading: [], failed: [] };
const partial: AgentModels = { ...whole, loading: [{ provider: 'codex', label: 'casa' }] };
const Probe = ({ open }: { open: boolean }) => { useAgentModels(server, open); return null; };

beforeEach(() => { vi.useFakeTimers(); read.mockReset(); useAgentModelsStore.setState({ byServer: {} }); });
afterEach(() => { vi.useRealTimers(); });

it('tentar de novo relê sem esperar o prazo da última leitura', async () => {
  read.mockResolvedValue({ ...whole, failed: [{ provider: 'codex', label: 'casa' }] });
  await ensureAgentModels(server);
  await ensureAgentModels(server);
  expect(read).toHaveBeenCalledTimes(1);
  await ensureAgentModels(server, true);
  expect(read).toHaveBeenCalledTimes(2);
});

it('com conta ainda respondendo, relê enquanto o @ está aberto e para quando ele fecha ou a lista fica completa', async () => {
  read.mockResolvedValue(partial);
  const root = createRoot(document.createElement('div'));
  const show = (open: boolean) => act(async () => root.render(createElement(Probe, { open })));
  const wait = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
  await show(true);
  expect(read.mock.calls.map(([, waitMs]) => waitMs)).toEqual([undefined, 8_000]);
  await wait(5_000);
  expect(read).toHaveBeenCalledTimes(4);
  await show(false);
  await wait(30_000);
  expect(read).toHaveBeenCalledTimes(4);
  read.mockResolvedValue(whole);
  await show(true);
  expect(read).toHaveBeenCalledTimes(5);
  await wait(30_000);
  expect(read).toHaveBeenCalledTimes(5);
  act(() => root.unmount());
});
