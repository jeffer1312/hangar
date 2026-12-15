// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import * as Linking from 'expo-linking';
import type { IntegrationPreset, IntegrationView } from '@hangar/core';
import IntegrationsScreen from '../../../app/config/integrations';
import { useServers } from '../../stores/servers';
import { rememberPendingOAuth } from '../../stores/oauthPending';
import * as m from '@hangar/core/src/paraglide/messages';

const mocks = vi.hoisted(() => ({
  listCatalog: vi.fn(),
  listIntegrations: vi.fn(),
  listAgentMcpServers: vi.fn(),
  createIntegration: vi.fn(),
  listIntegrationTools: vi.fn(),
  startIntegrationOAuth: vi.fn(),
  updateIntegration: vi.fn(),
  registrarDiag: vi.fn(),
  oauthFinished: new Set<(serverId: string) => void>(),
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
vi.mock('expo-linking', () => ({ openURL: vi.fn(async () => true) }));
vi.mock('../../stores/oauthPending', () => ({
  rememberPendingOAuth: vi.fn(),
  onOAuthFinished: (listener: (serverId: string) => void) => { mocks.oauthFinished.add(listener); return () => { mocks.oauthFinished.delete(listener); }; },
}));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  listCatalog: mocks.listCatalog,
  listIntegrations: mocks.listIntegrations,
  listAgentMcpServers: mocks.listAgentMcpServers,
  createIntegration: mocks.createIntegration,
  listIntegrationTools: mocks.listIntegrationTools,
  startIntegrationOAuth: mocks.startIntegrationOAuth,
  updateIntegration: mocks.updateIntegration,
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
vi.mock('../../ui/Icon', () => ({ Icon: ({ name }: { name: string }) => createElement('i', { 'data-icon': name }) }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));

const srv = { id: 'a', label: 'a', baseUrl: 'https://a.test', token: 't' };

const slackPreset: IntegrationPreset = {
  id: 'slack-app',
  name: 'Slack',
  category: 'productivity',
  description: 'Busca de mensagens no Slack.',
  url: 'https://slack.com',
  url_editable: false,
  auth_kind: 'oauth_hangar_app',
  hangar_app: { service: 'slack' },
  default_scopes: [],
  requires_loopback_redirect: false,
  setup_guide: null,
  brand: { icon: 'slack', color: '#4A154B' },
};

const slack = (extra: Partial<IntegrationView> = {}): IntegrationView => ({
  id: 'slack-app',
  name: 'Slack',
  preset: 'slack-app',
  enabled: true,
  transport: { kind: 'builtin', service: 'slack' },
  auth: { kind: 'oauth_hangar_app' },
  policy: 'read_free_ask_write',
  pinned: false,
  projects: [],
  allowed_tools: [],
  created_at: 1,
  updated_at: 1,
  status: 'auth_required',
  account_label: null,
  ...extra,
});

const AUTHORIZE = 'https://slack.com/oauth/v2/authorize?client_id=12894633499463.12909866880946&state=st-1';

let container: HTMLElement;
let root: Root;

const button = (label: string) => container.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
const renderScreen = () => act(async () => { root.render(<IntegrationsScreen />); });

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.clearAllMocks();
  mocks.listAgentMcpServers.mockResolvedValue({ servers: [], unreadable: [] });
  mocks.listCatalog.mockResolvedValue([slackPreset]);
  mocks.listIntegrations.mockResolvedValue([]);
  mocks.listIntegrationTools.mockResolvedValue([]);
  useServers.setState({ servers: [srv], activeId: 'a', ready: true, vaultReadable: true });
  container = document.createElement('div');
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => { root.unmount(); });
  useServers.setState({ servers: [], activeId: null, ready: true, vaultReadable: true });
});

it('Slack do catálogo mostra só o aviso e o Conectar; conectar cria a nativa e abre o login guardando o servidor', async () => {
  await renderScreen();
  await act(async () => { button('Slack')!.click(); });

  const sheet = container.querySelector('section[aria-label="Slack"]');
  expect(sheet).not.toBeNull();
  expect(sheet!.textContent).toContain(m.integrations_slack_app_warning());
  expect(sheet!.querySelector(`textarea[aria-label="${m.integrations_field_url()}"]`)).toBeNull();
  expect(sheet!.querySelector(`textarea[aria-label="${m.integrations_field_client_id()}"]`)).toBeNull();
  expect(sheet!.querySelector(`textarea[aria-label="${m.integrations_field_client_secret()}"]`)).toBeNull();

  mocks.createIntegration.mockResolvedValueOnce(slack());
  mocks.listIntegrations.mockResolvedValue([slack()]);
  mocks.startIntegrationOAuth.mockResolvedValueOnce({ mode: 'open_url', authorize_url: AUTHORIZE, redirect_uri: 'hangar://slack/callback' });
  await act(async () => { button(m.integrations_connect())!.click(); });

  expect(mocks.createIntegration).toHaveBeenCalledTimes(1);
  expect(mocks.createIntegration.mock.calls[0][1]).toMatchObject({
    id: 'slack-app',
    name: 'Slack',
    preset: 'slack-app',
    transport: { kind: 'builtin', service: 'slack' },
    auth: { kind: 'oauth_hangar_app' },
  });
  expect(mocks.startIntegrationOAuth).toHaveBeenCalledWith(expect.objectContaining({ baseUrl: srv.baseUrl }), 'slack-app', expect.objectContaining({ origin_client: 'mobile' }));
  expect(rememberPendingOAuth).toHaveBeenCalledWith(AUTHORIZE, expect.objectContaining({ id: srv.id, baseUrl: srv.baseUrl }));
  expect(Linking.openURL).toHaveBeenCalledWith(AUTHORIZE);
  expect(vi.mocked(rememberPendingOAuth).mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(Linking.openURL).mock.invocationCallOrder[0]);
});

it('preset escondido (Slack manual antigo) fica fora da grade de adicionar', async () => {
  const legacy: IntegrationPreset = {
    ...slackPreset,
    id: 'slack',
    url: 'https://mcp.slack.com/mcp',
    auth_kind: 'oauth_manual_client',
    hangar_app: null,
    hidden: true,
  };
  mocks.listCatalog.mockResolvedValue([legacy, slackPreset]);
  await renderScreen();

  expect(container.querySelectorAll('button[aria-label="Slack"]')).toHaveLength(1);
});

it('conectada mostra a conta, token vencido oferece Reconectar e tipo desconhecido pede atualização', async () => {
  mocks.listIntegrations.mockResolvedValue([
    slack({ status: 'ready', account_label: 'Hangar Teste · contato' }),
    slack({ id: 'slack-app-2', status: 'auth_expired', account_label: 'Outro · eu' }),
    { ...slack({ id: 'futura' }), transport: { kind: 'websocket' } } as unknown as IntegrationView,
  ]);
  await renderScreen();

  expect(container.textContent).toContain('Hangar Teste · contato');
  expect(container.textContent).toContain(m.integrations_unknown_kind());

  await act(async () => { container.querySelectorAll<HTMLButtonElement>('button[aria-label="Slack"]')[1]!.click(); });
  expect(button(m.integrations_reconnect())).not.toBeNull();
});

it('login concluído pelo link com a tela aberta lê a lista de novo, só se for o servidor dela', async () => {
  await renderScreen();
  expect(mocks.listIntegrations).toHaveBeenCalledTimes(1);
  mocks.listIntegrations.mockResolvedValue([slack({ status: 'ready', account_label: 'Hangar Teste · contato' })]);
  await act(async () => { mocks.oauthFinished.forEach((listener) => listener('outro')); });
  expect(mocks.listIntegrations).toHaveBeenCalledTimes(1);
  await act(async () => { mocks.oauthFinished.forEach((listener) => listener(srv.id)); });
  expect(mocks.listIntegrations).toHaveBeenCalledTimes(2);
  expect(container.textContent).toContain('Hangar Teste · contato');
});

it('editar a do app do Hangar mostra só nome, política e projetos e não manda conexão', async () => {
  mocks.listIntegrations.mockResolvedValue([slack({ status: 'ready' })]);
  await renderScreen();
  await act(async () => { button('Slack')!.click(); });
  await act(async () => { button(m.integrations_edit())!.click(); });

  expect(container.querySelector(`textarea[aria-label="${m.integrations_field_name()}"]`)).not.toBeNull();
  expect(container.querySelector(`textarea[aria-label="${m.integrations_field_url()}"]`)).toBeNull();
  expect(container.querySelector(`textarea[aria-label="${m.integrations_field_command()}"]`)).toBeNull();
  expect(container.textContent).not.toContain(m.integrations_field_auth());

  mocks.updateIntegration.mockResolvedValueOnce(slack({ status: 'ready' }));
  await act(async () => { button(m.integrations_save())!.click(); });
  expect(mocks.updateIntegration).toHaveBeenCalledWith(expect.anything(), 'slack-app', { name: 'Slack', pinned: false });
});
