// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { Alert } from 'react-native';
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
  deleteIntegration: vi.fn(),
  registrarDiag: vi.fn(),
  rnOpenURL: vi.fn(async () => true),
  oauthFinished: new Set<(serverId: string) => void>(),
}));

vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return {
    ...native,
    AppState: { currentState: 'active', addEventListener: () => ({ remove: () => {} }) },
    Linking: { openURL: mocks.rnOpenURL },
    RefreshControl: () => null,
    TextInput: ({ value, accessibilityLabel }: { value?: string; accessibilityLabel?: string }) =>
      createElement('textarea', { value: value ?? '', 'aria-label': accessibilityLabel, readOnly: true }),
  };
});
vi.mock('expo-router', () => ({ Stack: { Screen: () => null } }));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 0 }));
vi.mock('expo-linking', () => ({ openURL: vi.fn(async () => true) }));
vi.mock('../../stores/oauthPending', () => ({
  rememberPendingOAuth: vi.fn(),
  onOAuthFinished: (listener: (serverId: string) => void) => { mocks.oauthFinished.add(listener); return () => { mocks.oauthFinished.delete(listener); }; },
}));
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
  startIntegrationOAuth: mocks.startIntegrationOAuth,
  updateIntegration: mocks.updateIntegration,
  deleteIntegration: mocks.deleteIntegration,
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
  await act(async () => { button(`${m.integrations_connect()} Slack`)!.click(); });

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

it('catálogo que falha não esconde a integração conectada: avisa no lugar dele e volta ao tentar de novo', async () => {
  mocks.listIntegrations.mockResolvedValue([slack({ status: 'ready', account_label: 'Hangar Teste · contato' })]);
  mocks.listCatalog.mockRejectedValueOnce(new Error('catalogo-fora'));
  await renderScreen();
  expect(container.textContent).toContain('Hangar Teste · contato');
  expect(container.textContent).toContain(m.integrations_catalog_load_error());
  expect(container.textContent).toContain('catalogo-fora');
  expect(container.textContent).not.toContain(m.integrations_catalog_empty());

  await act(async () => { button(m.integrations_retry())!.click(); });
  expect(mocks.listCatalog).toHaveBeenCalledTimes(2);
  expect(container.textContent).not.toContain(m.integrations_catalog_load_error());
  expect(container.textContent).toContain('Hangar Teste · contato');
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

  expect(container.querySelectorAll(`button[aria-label="${m.integrations_connect()} Slack"]`)).toHaveLength(1);
});

it('conectada mostra a conta, token vencido pede login na faixa e no detalhe, e tipo desconhecido pede atualização', async () => {
  mocks.listIntegrations.mockResolvedValue([
    slack({ status: 'ready', account_label: 'Hangar Teste · contato' }),
    slack({ id: 'slack-app-2', status: 'auth_expired', account_label: 'Outro · eu' }),
    { ...slack({ id: 'futura' }), transport: { kind: 'websocket' } } as unknown as IntegrationView,
  ]);
  await renderScreen();

  expect(container.textContent).toContain('Hangar Teste · contato');
  expect(container.textContent).toContain(m.integrations_unknown_kind());
  expect(container.textContent).toContain(m.integrations_hero_connected({ n: 1 }));
  expect(container.textContent).toContain(m.integrations_hero_attention({ n: 1 }));
  expect(container.textContent).toContain(m.integrations_attention_banner({ name: 'Slack' }));

  await act(async () => { container.querySelectorAll<HTMLButtonElement>('button[aria-label^="Slack,"]')[1]!.click(); });
  const sheet = container.querySelector('section[aria-label="Slack"]')!;
  expect(sheet.textContent).toContain(m.integrations_error_title());
  expect(sheet.querySelector(`button[aria-label="${m.integrations_login_again()}"]`)).not.toBeNull();
});

it('a que o servidor não leu mostra o motivo e só o Remover, sem esconder as outras', async () => {
  const unread = { ...slack({ id: 'quebrada', name: 'Quebrada', preset: null, status: 'error', last_error: 'falta o campo url' }),
    transport: { kind: 'unreadable' }, auth: { kind: 'none' } } as unknown as IntegrationView;
  mocks.listIntegrations.mockResolvedValue([slack({ status: 'ready', account_label: 'Hangar Teste · contato' }), unread]);
  mocks.deleteIntegration.mockResolvedValue(undefined);
  const alert = vi.spyOn(Alert, 'alert').mockImplementation(() => {});
  try {
    await renderScreen();
    expect(container.textContent).toContain('Hangar Teste · contato');
    expect(container.textContent).not.toContain(m.integrations_unknown_kind());

    await act(async () => { button(`Quebrada, ${m.integrations_unreadable()}`)!.click(); });
    const sheet = container.querySelector('section[aria-label="Quebrada"]')!;
    expect(sheet.textContent).toContain('falta o campo url');
    expect([...sheet.querySelectorAll('button')].map((b) => b.getAttribute('aria-label'))).toEqual([m.integrations_remove()]);
    expect(mocks.listIntegrationTools).not.toHaveBeenCalled();

    await act(async () => { button(m.integrations_remove())!.click(); });
    await act(async () => { alert.mock.calls[0]![2]!.find((b) => b.style === 'destructive')!.onPress!(); });
    expect(mocks.deleteIntegration).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ baseUrl: srv.baseUrl }), 'quebrada');
  } finally { alert.mockRestore(); }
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
  await act(async () => { button(`Slack, ${m.integrations_transport_builtin()}`)!.click(); });
  await act(async () => { button(m.integrations_edit())!.click(); });

  expect(container.querySelector(`textarea[aria-label="${m.integrations_field_name()}"]`)).not.toBeNull();
  expect(container.querySelector(`textarea[aria-label="${m.integrations_field_url()}"]`)).toBeNull();
  expect(container.querySelector(`textarea[aria-label="${m.integrations_field_command()}"]`)).toBeNull();
  expect(container.textContent).not.toContain(m.integrations_field_auth());

  mocks.updateIntegration.mockResolvedValueOnce(slack({ status: 'ready' }));
  await act(async () => { button(m.integrations_save())!.click(); });
  expect(mocks.updateIntegration).toHaveBeenCalledWith(expect.anything(), 'slack-app', { name: 'Slack', pinned: false });
});


const GMAIL_URL = 'https://gmailmcp.googleapis.com/mcp/v1self';
const VIDEO_URL = 'https://hangar.dev.br/assets/media/google-projeto-proprio-v1.mp4';

// Formato do `/catalog` para os Google de um clique: sem `hangar_app`.
const gmailAppPreset: IntegrationPreset = {
  id: 'google-gmail-app',
  name: 'Gmail',
  category: 'productivity',
  description: 'E-mail com um clique.',
  url: GMAIL_URL,
  url_editable: false,
  auth_kind: 'oauth_hangar_app',
  default_scopes: [],
  requires_loopback_redirect: true,
  setup_guide: null,
  brand: { icon: 'gmail', color: '#EA4335' },
  group: 'google',
  short_name: 'Gmail',
};

const gmailApp = (extra: Partial<IntegrationView> = {}): IntegrationView => ({
  ...slack(),
  id: 'google-gmail-app',
  name: 'Gmail',
  preset: 'google-gmail-app',
  transport: { kind: 'remote_http', url: GMAIL_URL, header_names: [] },
  auth: { kind: 'oauth_hangar_app' },
  ...extra,
});

it('Gmail de um clique conecta direto do cartão do Google; o detalhe mostra o aviso e o login segue pelo computador', async () => {
  mocks.listCatalog.mockResolvedValue([gmailAppPreset]);
  await renderScreen();
  expect(container.textContent).toContain(m.integrations_google_step2_title());

  mocks.createIntegration.mockResolvedValueOnce(gmailApp());
  mocks.listIntegrations.mockResolvedValue([gmailApp()]);
  mocks.startIntegrationOAuth.mockResolvedValueOnce({
    mode: 'handoff_desktop',
    authorize_url: 'https://accounts.google.com/o/oauth2/v2/auth?state=st-1',
    redirect_uri: 'http://127.0.0.1:8765/api/integrations/oauth/callback',
  });
  await act(async () => { button(`${m.integrations_connect()} Gmail`)!.click(); });

  const sheet = container.querySelector('section[aria-label="Gmail"]');
  expect(sheet!.textContent).toContain(m.integrations_google_app_warning());
  expect(sheet!.querySelector(`textarea[aria-label="${m.integrations_field_client_id()}"]`)).toBeNull();

  expect(mocks.createIntegration.mock.calls[0][1]).toMatchObject({
    preset: 'google-gmail-app',
    transport: { kind: 'remote_http', url: GMAIL_URL },
    auth: { kind: 'oauth_hangar_app' },
  });
  expect(mocks.startIntegrationOAuth).toHaveBeenCalledWith(expect.anything(), 'google-gmail-app', expect.objectContaining({ origin_client: 'mobile' }));
  expect(button(m.integrations_oauth_open_desktop())).not.toBeNull();
  expect(Linking.openURL).not.toHaveBeenCalled();
});

it('Gmail de um clique conectado mostra o e-mail no lugar do endereço, e editar não manda conexão', async () => {
  mocks.listIntegrations.mockResolvedValue([gmailApp({ status: 'ready', account_label: 'pessoa@gmail.com' })]);
  await renderScreen();
  expect(container.textContent).toContain('pessoa@gmail.com');

  await act(async () => { button('Gmail, pessoa@gmail.com')!.click(); });
  expect(container.querySelector('section[aria-label="Gmail"]')!.textContent).not.toContain(GMAIL_URL);
  await act(async () => { button(m.integrations_edit())!.click(); });
  expect(container.querySelector(`textarea[aria-label="${m.integrations_field_url()}"]`)).toBeNull();
  expect(container.textContent).not.toContain(m.integrations_field_auth());

  mocks.updateIntegration.mockResolvedValueOnce(gmailApp({ status: 'ready' }));
  await act(async () => { button(m.integrations_save())!.click(); });
  expect(mocks.updateIntegration).toHaveBeenCalledWith(expect.anything(), 'google-gmail-app', { name: 'Gmail', pinned: false });
});

it('guia do projeto próprio oferece o vídeo antes dos passos e o abre no navegador', async () => {
  mocks.listCatalog.mockResolvedValue([{
    ...gmailAppPreset,
    id: 'google-gmail',
    name: 'Gmail (projeto próprio)',
    auth_kind: 'oauth_manual_client',
    setup_guide: { title: 'Criar o acesso no Google Cloud (uma vez)', steps: ['Crie o projeto.'], video_url: VIDEO_URL },
  }]);
  await renderScreen();
  await act(async () => { button(`${m.integrations_connect()} Gmail (projeto próprio)`)!.click(); });

  const text = container.textContent ?? '';
  expect(text.indexOf(m.integrations_setup_video())).toBeGreaterThanOrEqual(0);
  expect(text.indexOf(m.integrations_setup_video())).toBeLessThan(text.indexOf('1. Crie o projeto.'));
  await act(async () => { button(m.integrations_setup_video())!.click(); });
  expect(mocks.rnOpenURL).toHaveBeenCalledWith(VIDEO_URL);
});


it('projeto próprio cria os serviços marcados com as credenciais já salvas e começa o login pelo primeiro', async () => {
  const own = (id: string, name: string): IntegrationPreset => ({
    ...gmailAppPreset,
    id,
    name,
    short_name: name,
    auth_kind: 'oauth_manual_client',
    url: `https://${id}.googleapis.test/mcp`,
    default_scopes: [`scope-${id}`],
    setup_guide: { title: 'guide', steps: [], video_url: 'https://youtu.be/SbOWaGgGjTw', redirect_uri: 'http://127.0.0.1:8765/cb' },
  });
  const saved = gmailApp({
    id: 'google-gmail', name: 'Gmail (projeto próprio)', preset: 'google-gmail', status: 'ready',
    auth: { kind: 'oauth_manual_client', client_id: 'cid', scopes: [] }, can_reuse_google_credentials: true,
  });
  mocks.listCatalog.mockResolvedValue([gmailAppPreset, own('google-gmail', 'Gmail (projeto próprio)'), own('google-drive', 'Drive (projeto próprio)')]);
  mocks.listIntegrations.mockResolvedValue([saved]);
  await renderScreen();
  await act(async () => { button(m.integrations_google_own_link())!.click(); });

  const sheet = container.querySelector(`section[aria-label="${m.integrations_own_title()}"]`)!;
  expect(sheet.textContent).toContain(m.integrations_own_video_caption());
  expect(sheet.textContent).toContain('http://127.0.0.1:8765/cb');
  await act(async () => { button(`${saved.name} (${saved.id})`)!.click(); });
  expect(sheet.querySelector(`textarea[aria-label="${m.integrations_field_client_id()}"]`)).toBeNull();

  const createdGmail = gmailApp({ id: 'google-gmail-2', preset: 'google-gmail', auth: { kind: 'oauth_manual_client', client_id: '', scopes: [] } });
  const createdDrive = gmailApp({ id: 'google-drive', name: 'Drive', preset: 'google-drive', auth: { kind: 'oauth_manual_client', client_id: '', scopes: [] } });
  mocks.createIntegration.mockResolvedValueOnce(createdGmail).mockResolvedValueOnce(createdDrive);
  mocks.listIntegrations.mockResolvedValue([saved, createdGmail, createdDrive]);
  mocks.startIntegrationOAuth.mockResolvedValueOnce({ mode: 'handoff_desktop', authorize_url: 'https://accounts.google.com/x', redirect_uri: 'http://127.0.0.1:8765/cb' });
  await act(async () => { sheet.querySelector<HTMLButtonElement>(`button[aria-label="${m.integrations_connect()}"]`)!.click(); });

  expect(mocks.createIntegration.mock.calls.map((call) => call[1])).toEqual([
    expect.objectContaining({
      id: 'google-gmail-2', preset: 'google-gmail', reuse_google_credentials_from: 'google-gmail',
      auth: { kind: 'oauth_manual_client', client_id: '', scopes: ['scope-google-gmail'] },
    }),
    expect.objectContaining({ id: 'google-drive', preset: 'google-drive', reuse_google_credentials_from: 'google-gmail' }),
  ]);
  expect(mocks.startIntegrationOAuth).toHaveBeenCalledTimes(1);
  expect(mocks.startIntegrationOAuth).toHaveBeenCalledWith(expect.anything(), 'google-gmail-2', expect.objectContaining({ origin_client: 'mobile' }));
});

it('projeto próprio mostra os passos do guia do primeiro marcado e, ao tentar de novo um lote que falhou no meio, relê a lista sem recriar', async () => {
  const own = (id: string, name: string): IntegrationPreset => ({
    ...gmailAppPreset,
    id,
    name,
    short_name: name,
    auth_kind: 'oauth_manual_client',
    url: `https://${id}.googleapis.test/mcp`,
    default_scopes: [`scope-${id}`],
    setup_guide: { title: 'guide', steps: [`Passo de ${id}`] },
  });
  const manual = { kind: 'oauth_manual_client' as const, client_id: '', scopes: [] };
  const saved = gmailApp({
    id: 'google-gmail', name: 'Gmail (projeto próprio)', preset: 'google-gmail', status: 'ready',
    auth: { kind: 'oauth_manual_client', client_id: 'cid', scopes: [] }, can_reuse_google_credentials: true,
  });
  mocks.listCatalog.mockResolvedValue([gmailAppPreset, own('google-gmail', 'Gmail (projeto próprio)'), own('google-drive', 'Drive (projeto próprio)')]);
  mocks.listIntegrations.mockResolvedValue([saved]);
  await renderScreen();
  await act(async () => { button(m.integrations_google_own_link())!.click(); });
  const ownSheet = () => container.querySelector(`section[aria-label="${m.integrations_own_title()}"]`);
  expect(ownSheet()!.textContent).toContain('Passo de google-gmail');
  await act(async () => { button(`${saved.name} (${saved.id})`)!.click(); });

  // A criação do Drive falha do lado do app, mas entra no servidor.
  const createdGmail = gmailApp({ id: 'google-gmail-2', preset: 'google-gmail', auth: manual });
  const lateDrive = gmailApp({ id: 'google-drive', name: 'Drive', preset: 'google-drive', auth: manual });
  mocks.createIntegration.mockResolvedValueOnce(createdGmail).mockRejectedValueOnce(new Error('timeout'));
  await act(async () => { ownSheet()!.querySelector<HTMLButtonElement>(`button[aria-label="${m.integrations_connect()}"]`)!.click(); });
  expect(mocks.createIntegration).toHaveBeenCalledTimes(2);
  expect(mocks.startIntegrationOAuth).not.toHaveBeenCalled();
  // Sobrou só o Drive marcado: o guia passa a ser o dele.
  expect(ownSheet()!.textContent).toContain('Passo de google-drive');

  mocks.listIntegrations.mockResolvedValue([saved, createdGmail, lateDrive]);
  mocks.startIntegrationOAuth.mockResolvedValueOnce({ mode: 'handoff_desktop', authorize_url: 'https://accounts.google.com/x', redirect_uri: 'http://127.0.0.1:8765/cb' });
  await act(async () => { ownSheet()!.querySelector<HTMLButtonElement>(`button[aria-label="${m.integrations_connect()}"]`)!.click(); });
  expect(mocks.createIntegration).toHaveBeenCalledTimes(2);
  expect(ownSheet()).toBeNull();
  expect(mocks.startIntegrationOAuth).toHaveBeenCalledWith(expect.anything(), 'google-drive', expect.objectContaining({ origin_client: 'mobile' }));
});
