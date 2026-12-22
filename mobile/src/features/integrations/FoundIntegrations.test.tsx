// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { AgentMcpScan, AgentMcpServer, CreateIntegrationInput, IntegrationView } from '@hangar/core';
import IntegrationsScreen from '../../../app/config/integrations';
import { useServers } from '../../stores/servers';
import * as m from '@hangar/core/src/paraglide/messages';

const mocks = vi.hoisted(() => ({
  listCatalog: vi.fn(),
  listIntegrations: vi.fn(),
  listAgentMcpServers: vi.fn(),
  createIntegration: vi.fn(),
  listIntegrationTools: vi.fn(),
  testIntegration: vi.fn(),
  registrarDiag: vi.fn(),
}));

vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return {
    ...native,
    AppState: { currentState: 'active', addEventListener: () => ({ remove: () => {} }) },
    RefreshControl: () => null,
    TextInput: ({ value, onChangeText, accessibilityLabel, editable }: {
      value?: string; onChangeText?: (value: string) => void; accessibilityLabel?: string; editable?: boolean;
    }) => createElement('textarea', {
      value: value ?? '',
      'aria-label': accessibilityLabel,
      disabled: editable === false,
      onChange: (event: { currentTarget: { value: string } }) => onChangeText?.(event.currentTarget.value),
    }),
  };
});
vi.mock('expo-router', () => ({ Stack: { Screen: () => null } }));
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true, useHeaderHeight: () => 0 }));
vi.mock('expo-linking', () => ({ openURL: vi.fn() }));
vi.mock('../config/Pagina', () => ({ Pagina: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  // A seção das outras máquinas lê a própria rota; sem máquina, ela some.
  listRemoteIntegrations: async () => [],
  listCatalog: mocks.listCatalog,
  listIntegrations: mocks.listIntegrations,
  listAgentMcpServers: mocks.listAgentMcpServers,
  createIntegration: mocks.createIntegration,
  listIntegrationTools: mocks.listIntegrationTools,
  testIntegration: mocks.testIntegration,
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
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));

const srv = { id: 'a', label: 'a', baseUrl: 'https://a.test', token: 't' };

const rea = (extra: Partial<AgentMcpServer> = {}): AgentMcpServer => ({
  name: 'rea',
  suggested_id: 'rea',
  transport: {
    kind: 'local_stdio',
    command: ['node', 'dist/server.js'],
    cwd: '/opt/rea',
    env: [
      { name: 'REA_TOKEN', value: '', to_enter: true },
      { name: 'HOME_DIR', value: '${HOME}', to_enter: false },
    ],
  },
  dropped: ['timeout'],
  sources: [
    { agent: 'claude', account: 'default', file: '~/.claude.json' },
    { agent: 'codex', account: 'default', file: '~/.codex/config.toml' },
    { agent: 'codex', account: 'jefferson', file: '~/.codex-jefferson/config.toml' },
  ],
  ...extra,
});

const scan = (servers: AgentMcpServer[]): AgentMcpScan => ({
  servers: [
    ...servers,
    {
      name: 'cloudflare',
      suggested_id: 'cloudflare-2',
      transport: { kind: 'remote_http', url: 'https://docs.mcp.cloudflare.com/mcp', headers: [], oauth: false },
      dropped: [],
      sources: [{ agent: 'antigravity', account: 'default', file: '~/.gemini/config/mcp_config.json' }],
      added_as: 'cloudflare',
    },
    {
      name: 'legacy',
      suggested_id: 'legacy',
      unsupported: 'sse',
      dropped: [],
      sources: [{ agent: 'claude', account: 'default', file: '~/.claude.json' }],
    },
  ],
  unreadable: [{ agent: 'pi', account: 'default', file: '~/.pi/agent/mcp.json', reason: 'invalid' }],
});

const created = (): IntegrationView => ({
  id: 'rea',
  name: 'rea',
  preset: null,
  enabled: true,
  transport: { kind: 'local_stdio', command: ['node', 'dist/server.js'], cwd: '/opt/rea', env_keys: ['REA_TOKEN', 'HOME_DIR'] },
  auth: { kind: 'none' },
  policy: 'read_free_ask_write',
  pinned: false,
  projects: [],
  allowed_tools: [],
  created_at: 1,
  updated_at: 1,
  status: 'ready',
});

let container: HTMLElement;
let root: Root;

const field = (label: string) => container.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`);

async function setField(label: string, value: string) {
  const el = field(label);
  expect(el, label).not.toBeNull();
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(el, value);
    el!.dispatchEvent(new Event('input', { bubbles: true }));
  });
}

const renderScreen = () => act(async () => { root.render(<IntegrationsScreen />); });

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.clearAllMocks();
  mocks.listAgentMcpServers.mockReset();
  mocks.listCatalog.mockResolvedValue([]);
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

it('lista os MCPs achados: só o que dá para adicionar é tocável, e o arquivo ilegível aparece', async () => {
  mocks.listAgentMcpServers.mockResolvedValue(scan([rea()]));
  await renderScreen();

  expect(container.textContent).toContain(m.integrations_found_heading());
  expect(container.textContent).toContain(m.integrations_found_hint());
  expect(container.textContent).toContain(m.integrations_found_unreadable({ files: '~/.pi/agent/mcp.json' }));

  const add = container.querySelector<HTMLButtonElement>('button[aria-label="rea"]');
  expect(add).not.toBeNull();
  expect(add!.textContent).toContain(m.integrations_found_add());
  expect(add!.textContent).toContain(`Claude, Codex · ${m.integrations_found_files({ n: 3 })} · ${m.integrations_found_kind_stdio()}`);

  expect(container.querySelector('button[aria-label="cloudflare"]')).toBeNull();
  expect(container.querySelector('button[aria-label="legacy"]')).toBeNull();
  expect(container.textContent).toContain(m.integrations_found_added_short());
  expect(container.textContent).toContain(m.integrations_found_unsupported());
});

it('carregando, erro com Tentar novamente e vazio', async () => {
  let fail!: (e: Error) => void;
  mocks.listAgentMcpServers.mockImplementationOnce(() => new Promise((_resolve, reject) => { fail = reject; }));
  await renderScreen();
  expect(container.textContent).toContain(m.integrations_found_loading());

  await act(async () => { fail(new Error('503 do servidor')); });
  expect(container.textContent).toContain(m.integrations_found_error());
  expect(container.textContent).toContain('503 do servidor');
  // A lista das configuradas não cai junto.
  expect(container.textContent).toContain(m.integrations_empty());

  mocks.listAgentMcpServers.mockResolvedValueOnce({ servers: [], unreadable: [] });
  await act(async () => {
    container.querySelector<HTMLButtonElement>(`button[aria-label="${m.integrations_retry()}"]`)!.click();
  });
  expect(container.textContent).not.toContain(m.integrations_found_error());
  expect(container.textContent).toContain(m.integrations_found_empty());
  expect(container.textContent).toContain(m.integrations_found_empty_hint());
});

it('Adicionar abre o editor preenchido, salva pelo POST de sempre e relê a lista dos agentes', async () => {
  mocks.listAgentMcpServers.mockResolvedValueOnce(scan([rea()]));
  await renderScreen();

  await act(async () => { container.querySelector<HTMLButtonElement>('button[aria-label="rea"]')!.click(); });
  const sheet = container.querySelector(`section[aria-label="${m.integrations_found_add()}"]`);
  expect(sheet).not.toBeNull();
  expect(sheet!.textContent).toContain(m.integrations_found_from_note({ from: `Claude, Codex · ${m.integrations_found_files({ n: 3 })}` }));
  expect(sheet!.textContent).toContain(m.integrations_found_dropped({ settings: 'timeout' }));
  expect(field(m.integrations_field_id())!.value).toBe('rea');
  expect(field(m.integrations_field_name())!.value).toBe('rea');
  expect(field(m.integrations_field_command())!.value).toBe('node dist/server.js');
  expect(field(m.integrations_field_cwd())!.value).toBe('/opt/rea');
  expect(field('REA_TOKEN')!.value).toBe('');
  expect(field('HOME_DIR')!.value).toBe('${HOME}');
  expect(sheet!.textContent).toContain(m.integrations_found_enter_again());

  await setField('REA_TOKEN', 'tok');
  expect(sheet!.textContent).not.toContain(m.integrations_found_enter_again());

  mocks.createIntegration.mockResolvedValueOnce(created());
  mocks.listIntegrations.mockResolvedValueOnce([created()]);
  mocks.listAgentMcpServers.mockResolvedValueOnce(scan([rea({ added_as: 'rea' })]));
  await act(async () => {
    container.querySelector<HTMLButtonElement>(`button[aria-label="${m.integrations_save()}"]`)!.click();
  });

  expect(mocks.createIntegration).toHaveBeenCalledTimes(1);
  const body = mocks.createIntegration.mock.calls[0][1] as CreateIntegrationInput;
  expect(body).toMatchObject({
    id: 'rea',
    name: 'rea',
    preset: null,
    transport: { kind: 'local_stdio', command: ['node', 'dist/server.js'], cwd: '/opt/rea', env_keys: ['REA_TOKEN', 'HOME_DIR'] },
    auth: { kind: 'none' },
    policy: 'read_free_ask_write',
    pinned: false,
  });
  expect({ ...body.secrets!.env }).toEqual({ REA_TOKEN: 'tok', HOME_DIR: '${HOME}' });

  expect(mocks.listAgentMcpServers).toHaveBeenCalledTimes(2);
  // Agora "rea" também é "Já adicionada", ao lado da cloudflare.
  expect(container.textContent!.split(m.integrations_found_added_short()).length - 1).toBe(2);
});

it('remota com token a digitar de novo e OAuth do agente avisam no editor', async () => {
  const github: AgentMcpServer = {
    name: 'github',
    suggested_id: 'github',
    transport: {
      kind: 'remote_http',
      url: 'https://api.example.com/mcp',
      headers: [{ name: 'X-Team', value: 'core', to_enter: false }],
      bearer: { name: 'Authorization', value: '', to_enter: true },
      oauth: false,
    },
    dropped: [],
    sources: [{ agent: 'kimi', account: 'default', file: '~/.kimi-code/config.toml' }],
  };
  const higgs: AgentMcpServer = {
    name: 'higgs',
    suggested_id: 'higgs',
    transport: { kind: 'remote_http', url: 'https://mcp.example.org/mcp', headers: [], oauth: true },
    dropped: [],
    sources: [{ agent: 'claude', account: 'default', file: '~/.claude.json' }],
  };
  mocks.listAgentMcpServers.mockResolvedValue({ servers: [github, higgs], unreadable: [] });
  await renderScreen();

  await act(async () => { container.querySelector<HTMLButtonElement>('button[aria-label="github"]')!.click(); });
  expect(field(m.integrations_field_url())!.value).toBe('https://api.example.com/mcp');
  expect(field(m.integrations_field_bearer())!.value).toBe('');
  expect(field('X-Team')!.value).toBe('core');
  expect(container.textContent).toContain(m.integrations_found_enter_again());
  await act(async () => {
    container.querySelector<HTMLButtonElement>(`button[aria-label="${m.integrations_cancel()}"]`)!.click();
  });

  await act(async () => { container.querySelector<HTMLButtonElement>('button[aria-label="higgs"]')!.click(); });
  const oauth = container.querySelector(`button[aria-label="${m.integrations_auth_oauth_dcr()}"]`);
  expect(oauth!.querySelector('i[data-icon="Check"]')).not.toBeNull();
  expect(container.textContent).toContain(m.integrations_found_oauth_again());
});
