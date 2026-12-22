// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { IntegrationView, RemoteMachine } from '@hangar/core';
import IntegrationsScreen from '../../../app/config/integrations';
import { useServers } from '../../stores/servers';
import { toast } from '../../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';

const mocks = vi.hoisted(() => ({
  listCatalog: vi.fn(),
  listIntegrations: vi.fn(),
  listAgentMcpServers: vi.fn(),
  listIntegrationTools: vi.fn(),
  updateIntegration: vi.fn(),
  listRemoteIntegrations: vi.fn(),
  setRemoteHidden: vi.fn(),
  copyIntegration: vi.fn(),
  copyIntegrationHere: vi.fn(),
  registrarDiag: vi.fn(),
}));

vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return {
    ...native,
    AppState: { currentState: 'active', addEventListener: () => ({ remove: () => {} }) },
    RefreshControl: () => null,
    TextInput: ({ value, accessibilityLabel }: { value?: string; accessibilityLabel?: string }) =>
      createElement('textarea', { value: value ?? '', 'aria-label': accessibilityLabel, readOnly: true }),
  };
});
vi.mock('expo-router', () => ({ Stack: { Screen: () => null } }));
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true, useHeaderHeight: () => 0 }));
vi.mock('expo-linking', () => ({ openURL: vi.fn(async () => true) }));
vi.mock('../../stores/oauthPending', () => ({ rememberPendingOAuth: vi.fn(), onOAuthFinished: () => () => {} }));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  listCatalog: mocks.listCatalog,
  listIntegrations: mocks.listIntegrations,
  listAgentMcpServers: mocks.listAgentMcpServers,
  listIntegrationTools: mocks.listIntegrationTools,
  updateIntegration: mocks.updateIntegration,
  listRemoteIntegrations: mocks.listRemoteIntegrations,
  setRemoteHidden: mocks.setRemoteHidden,
  copyIntegration: mocks.copyIntegration,
  copyIntegrationHere: mocks.copyIntegrationHere,
  registrarDiag: mocks.registrarDiag,
}));
vi.mock('../machines/parts', () => ({
  MachineSheet: ({ title, children }: { title: string; children: ReactNode }) =>
    createElement('section', { 'aria-label': title }, children),
  Notice: ({ text }: { text: string }) => (text ? createElement('div', { role: 'alert' }, text) : null),
}));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn(async () => true) }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, set: () => {}, remove: () => {} }) }));
vi.mock('../../ui/Icon', () => ({ Icon: ({ name }: { name: string }) => createElement('i', { 'data-icon': name }), isIconName: () => true }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn(), aviso: vi.fn() } }));

const srv = { id: 'a', label: 'a', baseUrl: 'https://a.test', token: 't' };

const gmail = (extra: Partial<IntegrationView> = {}): IntegrationView => ({
  id: 'gmail',
  name: 'Gmail',
  preset: null,
  enabled: true,
  transport: { kind: 'remote_http', url: 'https://gmailmcp.googleapis.com/mcp/v1', header_names: [] },
  auth: { kind: 'oauth_dcr' },
  policy: 'read_free_ask_write',
  pinned: false,
  projects: [],
  allowed_tools: [],
  created_at: 1,
  updated_at: 1,
  status: 'ready',
  ...extra,
});

const machines = (): RemoteMachine[] => [
  {
    server_id: 'srv-nb', name: 'notebook', online: true, last_seen: '2026-12-17T12:00:00Z', outdated: false,
    integrations: [{ id: 'agenda', name: 'Google Agenda', status: 'ready', policy: 'read_free_ask_write', account_label: 'eu@x.com', hidden_here: false }],
  },
  {
    server_id: 'srv-delphi', name: 'delphi-02', online: false, last_seen: '2026-12-17T10:00:00Z', outdated: false,
    integrations: [{ id: 'slack', name: 'Slack', status: 'ready', policy: 'read_free_ask_write', hidden_here: false }],
  },
  { server_id: 'srv-old', name: 'velho', online: true, last_seen: null, outdated: true, integrations: [] },
];

let container: HTMLElement;
let root: Root;

const button = (label: string) => container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
const control = (role: string, label: string) => container.querySelector<HTMLElement>(`[role="${role}"][aria-label="${label}"]`);
const renderScreen = () => act(async () => { root.render(<IntegrationsScreen />); });

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.clearAllMocks();
  vi.spyOn(Date, 'now').mockReturnValue(Date.parse('2026-12-17T12:00:00Z'));
  mocks.listAgentMcpServers.mockResolvedValue({ servers: [], unreadable: [] });
  mocks.listCatalog.mockResolvedValue([]);
  mocks.listIntegrations.mockResolvedValue([]);
  mocks.listIntegrationTools.mockResolvedValue([]);
  mocks.listRemoteIntegrations.mockResolvedValue(machines());
  useServers.setState({ servers: [srv], activeId: 'a', ready: true, vaultReadable: true });
  container = document.createElement('div');
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => { root.unmount(); });
  vi.restoreAllMocks();
  useServers.setState({ servers: [], activeId: null, ready: true, vaultReadable: true });
});

it('"Em outras máquinas": um cartão por máquina, com estado, visto por último e o que ela repassa', async () => {
  await renderScreen();

  expect(container.textContent).toContain(m.integrations_remote_heading());
  expect(container.textContent).toContain('notebook');
  expect(container.textContent).toContain(m.integrations_remote_online());
  expect(container.textContent).toContain('eu@x.com');
  expect(container.textContent).toContain(m.integrations_remote_available());
  expect(container.textContent).toContain(m.integrations_remote_offline_seen({ ago: m.tempo_h_atras({ n: 2 }) }));
  expect(container.textContent).toContain(m.integrations_remote_offline_pill());
  expect(container.textContent).toContain(m.integrations_remote_outdated_hint({ machine: 'velho' }));
  expect(container.textContent).toContain(m.integrations_remote_none_shared());
  // A dona desligada não copia; a ligada sim.
  expect(button(`${m.integrations_remote_copy_here()} Slack`)!.disabled).toBe(true);
  expect(button(`${m.integrations_remote_copy_here()} Google Agenda`)!.disabled).toBe(false);
});

it('sem outra máquina a seção some; falha de leitura fica na seção e a página continua', async () => {
  mocks.listRemoteIntegrations.mockResolvedValueOnce([]);
  await renderScreen();
  expect(container.textContent).not.toContain(m.integrations_remote_heading());
  expect(container.textContent).toContain(m.integrations_mine_heading());

  await act(async () => { root.unmount(); });
  root = createRoot(container);
  mocks.listRemoteIntegrations.mockRejectedValueOnce(Object.assign(new Error('boom'), { code: 'x' }));
  await renderScreen();
  expect(container.textContent).toContain(m.integrations_remote_heading());
  expect(container.textContent).toContain('boom');
  expect(container.textContent).toContain(m.integrations_mine_heading());
  await act(async () => { button(m.integrations_retry())!.click(); });
  expect(mocks.listRemoteIntegrations).toHaveBeenCalledTimes(3);
  expect(container.textContent).toContain('notebook');
});

it('"Usar daqui" grava a chave id@server_id, vale com a dona desligada e troca a pílula', async () => {
  await renderScreen();
  mocks.setRemoteHidden.mockResolvedValueOnce(['slack@srv-delphi']);
  await act(async () => { control('switch', `${m.integrations_remote_use_here()} Slack`)!.click(); });

  expect(mocks.setRemoteHidden).toHaveBeenCalledWith(expect.objectContaining({ baseUrl: srv.baseUrl }), 'slack@srv-delphi', true);
  expect(container.textContent).toContain(m.integrations_remote_hidden());
  expect(control('switch', `${m.integrations_remote_use_here()} Slack`)!.getAttribute('aria-checked')).toBe('false');
});

it('"Copiar para esta máquina" pede à dona e diz o resultado; recarrega a lista', async () => {
  await renderScreen();
  mocks.copyIntegrationHere.mockResolvedValueOnce([{ server_id: 'srv-me', status: 'copied' }]);
  const before = mocks.listIntegrations.mock.calls.length;
  await act(async () => { button(`${m.integrations_remote_copy_here()} Google Agenda`)!.click(); });

  expect(mocks.copyIntegrationHere).toHaveBeenCalledWith(expect.objectContaining({ baseUrl: srv.baseUrl }), 'srv-nb', 'agenda');
  expect(toast.ok).toHaveBeenCalledWith(m.integrations_copy_result_copied({ machine: m.integrations_this_machine() }));
  expect(mocks.listIntegrations.mock.calls.length).toBeGreaterThan(before);

  mocks.copyIntegrationHere.mockRejectedValueOnce(Object.assign(new Error('503'), { code: 'integration_owner_offline' }));
  await act(async () => { button(`${m.integrations_remote_copy_here()} Google Agenda`)!.click(); });
  expect(toast.erro).toHaveBeenCalledWith(m.integrations_err_owner_offline());
});

it('detalhe: repasse por máquina, cópia existente sem chave e cópia na fila', async () => {
  mocks.listIntegrations.mockResolvedValue([gmail({
    login_members: ['me', 'srv-nb'],
    copies: [{ server_id: 'srv-delphi', status: 'queued', at: '2026-12-17T11:00:00Z' }],
  })]);
  await renderScreen();
  await act(async () => { container.querySelector<HTMLButtonElement>('button[aria-label^="Gmail,"]')!.click(); });
  const sheet = container.querySelector('section[aria-label="Gmail"]')!;

  expect(sheet.textContent).toContain(m.integrations_share_hint({ name: 'Gmail' }));
  expect(sheet.textContent).toContain(m.integrations_copy_to_has_copy());
  expect(control('switch', m.integrations_share_toggle({ machine: 'notebook' }))).toBeNull();
  expect(sheet.textContent).toContain(m.integrations_share_offline_on());
  expect(sheet.textContent).toContain(m.integrations_copies_queued({ machine: 'delphi-02' }));

  mocks.updateIntegration.mockResolvedValueOnce(gmail({ share: { mode: 'only', machines: ['srv-old'] } }));
  await act(async () => { control('switch', m.integrations_share_toggle({ machine: 'delphi-02' }))!.click(); });
  expect(mocks.updateIntegration).toHaveBeenCalledWith(
    expect.objectContaining({ baseUrl: srv.baseUrl }), 'gmail', { share: { mode: 'only', machines: ['srv-old'] } },
  );
});

it('"Copiar para…" marca as máquinas, a antiga e a que tem cópia não se marcam, e mostra o resultado de cada uma', async () => {
  mocks.listIntegrations.mockResolvedValue([gmail({ login_members: ['me', 'srv-nb'] })]);
  await renderScreen();
  await act(async () => { container.querySelector<HTMLButtonElement>('button[aria-label^="Gmail,"]')!.click(); });
  await act(async () => { button(m.integrations_copy_to())!.click(); });

  const sheet = container.querySelector(`section[aria-label="${m.integrations_copy_to_title({ name: 'Gmail' })}"]`)!;
  expect(sheet).not.toBeNull();
  expect(container.querySelector('section[aria-label="Gmail"]')).toBeNull();
  expect(control('checkbox', 'notebook')!.matches(':disabled, [aria-disabled="true"]')).toBe(true);
  expect(control('checkbox', 'velho')!.matches(':disabled, [aria-disabled="true"]')).toBe(true);
  expect(sheet.textContent).toContain(m.integrations_copy_to_offline());
  expect(button(m.integrations_copy_to_submit())!.disabled).toBe(true);

  mocks.copyIntegration.mockResolvedValueOnce([{ server_id: 'srv-delphi', status: 'queued' }]);
  await act(async () => { control('checkbox', 'delphi-02')!.click(); });
  await act(async () => { button(m.integrations_copy_to_submit())!.click(); });

  expect(mocks.copyIntegration).toHaveBeenCalledWith(expect.objectContaining({ baseUrl: srv.baseUrl }), 'gmail', ['srv-delphi']);
  expect(sheet.textContent).toContain(m.integrations_copy_result_queued({ machine: 'delphi-02' }));
  expect(toast.ok).toHaveBeenCalledWith(m.integrations_copy_result_queued({ machine: 'delphi-02' }));
});

it('"Copiar para…" de integração só local avisa e não copia; sem Slack, sem o aviso da troca de acesso', async () => {
  mocks.listIntegrations.mockResolvedValue([
    gmail({ id: 'local', name: 'Local', transport: { kind: 'local_stdio', command: ['npx', 'x'], env_keys: [] } }),
  ]);
  await renderScreen();
  await act(async () => { container.querySelector<HTMLButtonElement>('button[aria-label^="Local,"]')!.click(); });
  await act(async () => { button(m.integrations_copy_to())!.click(); });

  expect(container.textContent).toContain(m.integrations_copy_to_local_only());
  expect(control('checkbox', 'delphi-02')!.matches(':disabled, [aria-disabled="true"]')).toBe(true);
  expect(button(m.integrations_copy_to_submit())!.disabled).toBe(true);
  expect(container.textContent).not.toContain(m.integrations_copy_to_rotating({ name: 'Local' }));
});
