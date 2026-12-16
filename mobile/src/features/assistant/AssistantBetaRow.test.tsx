// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi, type MockInstance } from 'vitest';
import { configureApi, _limparEsfriamentoParaTestes } from '@hangar/core';
import { _resetApiEnvForTests } from '../../../../packages/core/src/apiEnv';

vi.mock('../config/SettingsRow', () => ({ SettingsRow: ({ right }: { right: ReactNode }) => createElement('div', null, right) }));
vi.mock('../../ui/haptics', () => ({ haptic: { selection: () => {}, success: () => {}, error: () => {} } }));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  Switch: ({ value, onValueChange, disabled }: { value: boolean; onValueChange: (v: boolean) => void; disabled: boolean }) =>
    createElement('button', { role: 'switch', 'aria-checked': value, disabled, onClick: () => onValueChange(!value) }),
}));
vi.mock('../../stores/servers', async () => {
  const { create } = await import('zustand');
  const useServers = create(() => ({ servers: [] as { id: string; label: string; baseUrl: string; token: string }[], activeId: null as string | null }));
  return { useServers };
});

import { useServers } from '../../stores/servers';
import { AssistantBetaRow } from './AssistantBetaRow';
import { useAssistantBeta } from './model';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const settings = { enabled: false, beta: true, configured: true, enabled_at: null, times: ['08:00'], weekdays: [1], model: 'sonnet', budget_usd: 0.5, notes: [] };
const status = (machine: string, extra: Partial<typeof settings>) => ({ machine, running: false, next_run_at: null, integrations: [], settings: { ...settings, ...extra } });
// A ativa está no Beta mas desligada; a outra tem o Assistente ligado fora do Beta: é ela que rodaria.
const answers: Record<string, ReturnType<typeof status>> = { 'ativa.test': status('ativa', {}), 'ligada.test': status('ligada', { enabled: true, beta: false }) };
let root: Root;
let host: HTMLDivElement;
let fetchMock: MockInstance<typeof globalThis.fetch>;

beforeEach(() => {
  _resetApiEnvForTests(); _limparEsfriamentoParaTestes();
  useAssistantBeta.setState({ beta: false, owner: null });
  useServers.setState({ servers: [
    { id: 'ativa', label: 'Ativa', baseUrl: 'https://ativa.test', token: 't1' },
    { id: 'ligada', label: 'Ligada', baseUrl: 'https://ligada.test', token: 't2' },
  ], activeId: 'ativa' });
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
  fetchMock = vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
    const { hostname, pathname } = new URL(String(url));
    if (pathname === '/api/assistant/beta' && init?.method === 'PUT') {
      const beta = JSON.parse(String(init.body)).beta as boolean;
      answers[hostname] = { ...answers[hostname], settings: { ...answers[hostname].settings, beta } };
    } else if (pathname !== '/api/assistant') throw new Error(`Rota inesperada: ${init?.method ?? 'GET'} ${String(url)}`);
    return new Response(JSON.stringify(answers[hostname]), { status: 200 });
  });
  host = document.createElement('div'); root = createRoot(host);
});
afterEach(async () => { await act(async () => root.unmount()); vi.restoreAllMocks(); _resetApiEnvForTests(); _limparEsfriamentoParaTestes(); });

it('o interruptor grava só o Beta, na máquina com o Assistente ligado mesmo fora do Beta', async () => {
  await act(async () => { root.render(createElement(AssistantBetaRow)); });
  const toggle = () => host.querySelector<HTMLButtonElement>('[role="switch"]')!;
  await act(async () => { await vi.waitFor(() => expect(toggle().disabled).toBe(false)); });
  expect(toggle().getAttribute('aria-checked')).toBe('false');
  await act(async () => toggle().click());
  await act(async () => { await vi.waitFor(() => expect(toggle().getAttribute('aria-checked')).toBe('true')); });
  const puts = fetchMock.mock.calls.filter(([, init]) => init?.method === 'PUT');
  expect(puts).toHaveLength(1);
  expect(new URL(String(puts[0][0])).href).toBe('https://ligada.test/api/assistant/beta');
  expect(JSON.parse(String(puts[0][1]?.body))).toEqual({ beta: true });
});
