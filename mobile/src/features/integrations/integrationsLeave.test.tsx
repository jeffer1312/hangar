// @vitest-environment happy-dom
import { gmail } from '../../tests/integrationsScreen.nativeSetup';
import { act, createElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { TestIntegrationResult } from '@hangar/core';
import IntegrationsScreen from '../../../app/config/integrations';
import { useServers } from '../../stores/servers';
import * as m from '@hangar/core/src/paraglide/messages';
import { resetKept } from '../config/keptState';
import { setFieldValue } from '../../tests/dom';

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
  testIntegration: vi.fn(),
}));

vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  return {
    ...native,
    AppState: { currentState: 'active', addEventListener: () => ({ remove: () => {} }) },
    RefreshControl: () => null,
    TextInput: ({ value, accessibilityLabel, onChangeText }: { value?: string; accessibilityLabel?: string; onChangeText?: (t: string) => void }) =>
      createElement('textarea', { value: value ?? '', 'aria-label': accessibilityLabel,
        onInput: (e: { currentTarget: HTMLTextAreaElement }) => onChangeText?.(e.currentTarget.value) }),
  };
});
vi.mock('expo-linking', () => ({ openURL: vi.fn(async () => true) }));
vi.mock('../../stores/oauthPending', () => ({ rememberPendingOAuth: vi.fn(), onOAuthFinished: () => () => {} }));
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
  testIntegration: mocks.testIntegration,
}));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn(), aviso: vi.fn() } }));

const srv = { id: 'a', label: 'a', baseUrl: 'https://a.test', token: 't' };

let container: HTMLElement;
let root: Root;

const button = (label: string) => container.querySelector<HTMLElement>(`[aria-label="${label}"]`);
const buttonStarting = (label: string) => [...container.querySelectorAll<HTMLElement>('[aria-label]')].find((b) => b.getAttribute('aria-label')!.startsWith(label));
const field = (label: string) => container.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`);
const renderScreen = () => act(async () => { root.render(<IntegrationsScreen />); });
async function leave() {
  await act(async () => { root.unmount(); });
  root = createRoot(container);
}
const type = (label: string, value: string) => act(async () => setFieldValue(field(label)!, value));

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  vi.clearAllMocks();
  mocks.listAgentMcpServers.mockResolvedValue({ servers: [], unreadable: [] });
  mocks.listCatalog.mockResolvedValue([]);
  mocks.listIntegrations.mockResolvedValue([gmail()]);
  mocks.listIntegrationTools.mockResolvedValue([]);
  mocks.listRemoteIntegrations.mockResolvedValue([]);
  useServers.setState({ servers: [srv], activeId: 'a', ready: true, vaultReadable: true });
  container = document.createElement('div');
  root = createRoot(container);
});
afterEach(async () => {
  await act(async () => { root.unmount(); });
});

it('o teste de conexão segue com a tela fechada e o resultado aparece ao voltar', async () => {
  let finish: (r: TestIntegrationResult) => void = () => {};
  mocks.testIntegration.mockReturnValue(new Promise<TestIntegrationResult>((resolve) => { finish = resolve; }));
  await renderScreen();
  await act(async () => { buttonStarting('Gmail, ')!.click(); });
  await act(async () => { button(m.integrations_test_connection())!.click(); });
  expect(mocks.testIntegration).toHaveBeenCalledWith(srv, 'gmail');
  await leave();

  await act(async () => finish({ status: 'ready', tools: [{ name: 'send' }, { name: 'read' }] } as unknown as TestIntegrationResult));
  await renderScreen();
  expect(container.querySelector('section[aria-label="Gmail"]')?.textContent).toContain(m.integrations_test_ok({ n: 2 }));
});

it('a releitura que falha na volta não esconde as ferramentas do teste que terminou com a tela fechada', async () => {
  resetKept();
  let finish: (r: TestIntegrationResult) => void = () => {};
  mocks.testIntegration.mockReturnValue(new Promise<TestIntegrationResult>((resolve) => { finish = resolve; }));
  await renderScreen();
  await act(async () => { buttonStarting('Gmail, ')!.click(); });
  await act(async () => { button(m.integrations_test_connection())!.click(); });
  await leave();

  await act(async () => finish({ status: 'ready', tools: [{ name: 'send' }, { name: 'read' }] } as unknown as TestIntegrationResult));
  mocks.listIntegrationTools.mockRejectedValue(new Error('fixture-tools-down'));
  await renderScreen();
  const sheet = container.querySelector('section[aria-label="Gmail"]')!;
  expect(sheet.textContent).toContain(m.integrations_test_ok({ n: 2 }));
  expect(sheet.textContent).toContain(m.integrations_tools_count_hint({ n: 2 }));
});

it('o rascunho do MCP próprio volta com a tela; os cabeçalhos (segredo) não', async () => {
  await renderScreen();
  await act(async () => { button(m.integrations_add_custom())!.click(); });
  await type(m.integrations_field_name(), 'Meu MCP');
  await type(m.integrations_field_headers(), 'Authorization: Bearer segredo');
  await leave();

  await renderScreen();
  expect(field(m.integrations_field_name())?.value).toBe('Meu MCP');
  expect(field(m.integrations_field_headers())?.value).toBe('');
});
