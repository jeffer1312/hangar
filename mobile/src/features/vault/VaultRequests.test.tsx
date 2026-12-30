// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { ServerBucket, VaultEvent } from '@hangar/core';
import { SessionVaultRequests, VaultRequestSheet, VaultRequests } from './VaultRequests';
import { openVaultRequest, useVaultTarget } from './target';
import { useSessions } from '../../stores/sessions';
import * as m from '@hangar/core/src/paraglide/messages';

const mocks = vi.hoisted(() => ({
  answerVaultRequest: vi.fn(),
  clipboardGet: vi.fn(),
  clipboardSet: vi.fn(),
  toastOk: vi.fn(),
  toastErro: vi.fn(),
  useIdentities: vi.fn(),
  known: true,
  reducedMotion: true,
}));

vi.mock('react-native-reanimated', async (importOriginal) => {
  const actual = await importOriginal<typeof import('react-native-reanimated')>();
  return { ...actual, useReducedMotion: () => mocks.reducedMotion };
});
vi.mock('@hangar/core', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@hangar/core')>();
  return { ...actual, answerVaultRequest: mocks.answerVaultRequest };
});
vi.mock('../../ui/Sheet', () => ({
  Sheet: ({ open, sizes, children }: { open?: boolean; sizes?: string[]; children: ReactNode }) =>
    open === false ? null : createElement('section', { 'data-sheet-sizes': (sizes ?? []).join(',') }, children),
}));
vi.mock('react-native-keyboard-controller', () => ({
  KeyboardAvoidingView: ({ children }: { children: ReactNode }) => children,
}));
vi.mock('expo-clipboard', () => ({
  getStringAsync: mocks.clipboardGet,
  setStringAsync: mocks.clipboardSet,
}));
vi.mock('expo-secure-store', () => ({ getItemAsync: async () => null, setItemAsync: async () => {}, deleteItemAsync: async () => {} }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, set: () => {}, remove: () => {} }) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: mocks.toastOk, erro: mocks.toastErro } }));
vi.mock('../pair/identities', () => ({
  useIdentities: (servers: unknown) => {
    mocks.useIdentities(servers);
    return { identities: new Map<string, string>(mocks.known ? [['a', 'a']] : []), loading: new Set() };
  },
}));

const approveReq = (id = 'r1', extra: Partial<VaultEvent['requests'][number]> = {}) => ({
  id,
  interaction_id: `i-${id}`,
  kind: 'approve' as const,
  origin: 'a::sessao',
  entry_name: 'github',
  reason: 'login',
  use: 'exec' as const,
  target: 'gh auth status',
  expires_at: 0,
  ...extra,
});

const entryReq = (id = 'e1', extra: Partial<VaultEvent['requests'][number]> = {}) => ({
  id,
  interaction_id: `i-${id}`,
  kind: 'entry' as const,
  origin: 'a::sessao',
  label: 'Token da Cloudflare',
  reason: 'Publicar o site',
  placeholder: 'cf_live_…',
  expires_at: 0,
  ...extra,
});

const bucket = (id: string, extra: Partial<ServerBucket> = {}) => ({
  server: { id, label: id, baseUrl: `https://${id}.test`, token: 't' },
  sessions: [],
  error: null,
  loaded: true,
  ...extra,
}) as unknown as ServerBucket;

let container: HTMLElement;
let root: Root;

const renderList = (byServer: ServerBucket[]) => act(async () => {
  useSessions.setState({ byServer });
  root.render(<><VaultRequests byServer={byServer} /><VaultRequestSheet /></>);
});

const noticeTitle = (label: string, count = 1) => m.vault_app_requests_title({ label, count });

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  container = document.createElement('div');
  root = createRoot(container);
  openVaultRequest(null);
  mocks.answerVaultRequest.mockReset().mockResolvedValue({});
  mocks.clipboardGet.mockReset().mockResolvedValue('cf_live_pasted');
  mocks.clipboardSet.mockReset().mockResolvedValue(undefined);
  mocks.toastOk.mockReset();
  mocks.toastErro.mockReset();
  mocks.useIdentities.mockReset();
  mocks.known = true;
  mocks.reducedMotion = true;
  useSessions.setState({ vault: { a: { state: 'open', requests: [approveReq()] } } });
});

afterEach(async () => {
  vi.useRealTimers();
  await act(async () => { root.unmount(); });
  useSessions.setState({ vault: {}, byServer: [] });
  openVaultRequest(null);
});

it('tocar no aviso do pedido pendente abre a folha compacta Passkey daquela máquina', async () => {
  await renderList([bucket('a'), bucket('b')]);
  const notices = [...container.querySelectorAll('button')].filter((b) => b.getAttribute('aria-label') === noticeTitle('a'));
  expect(notices).toHaveLength(1);
  expect(container.querySelector(`button[aria-label="${noticeTitle('b')}"]`)).toBeNull();
  expect(useVaultTarget.getState().target).toBeNull();

  await act(async () => { notices[0].click(); });

  expect(useVaultTarget.getState().target).toEqual({ serverId: 'a', requestId: null });
  expect(container.querySelector('section')?.getAttribute('data-sheet-sizes')).toBe('medium,large');
  expect(container.querySelector(`[aria-label="${m.vault_app_request_title()}"]`)).not.toBeNull();
  expect(container.textContent).toContain('gh auth status');
  expect(container.textContent).toContain(m.vault_app_allow_action());
});

it('o cartão diz que permitir vale até o fim da resposta só quando vale', async () => {
  const open = async (extra: object) => {
    useSessions.setState({ vault: { a: { state: 'open', requests: [approveReq('r1', extra)] } }, byServer: [bucket('a')] });
    await renderList([bucket('a')]);
    await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${noticeTitle('a')}"]`)?.click(); });
    expect(container.textContent).toContain('gh auth status');
  };
  await open({});
  expect(container.textContent).not.toContain(m.vault_app_whole_turn());
  await open({ whole_turn: true });
  expect(container.textContent).toContain(m.vault_app_whole_turn());
});

it('máquina com erro ou ainda carregando não mostra o aviso', async () => {
  await renderList([bucket('a', { error: 'offline' })]);
  expect(container.querySelector(`button[aria-label="${noticeTitle('a')}"]`)).toBeNull();
  await renderList([bucket('a', { loaded: false })]);
  expect(container.querySelector(`button[aria-label="${noticeTitle('a')}"]`)).toBeNull();
});

it('no chat da sessão que pediu, o cartão fechado abre aquele pedido; em outra sessão, nada', async () => {
  useSessions.setState({ byServer: [bucket('a')] });
  const banner = m.vault_app_session_approve({ entry: 'github' });
  await act(async () => { root.render(<SessionVaultRequests serverId="a" name="outra" />); });
  expect(container.querySelector(`button[aria-label="${banner}"]`)).toBeNull();

  await act(async () => { root.render(<><SessionVaultRequests serverId="a" name="sessao" /><VaultRequestSheet /></>); });
  await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${banner}"]`)!.click(); });

  expect(useVaultTarget.getState().target).toEqual({ serverId: 'a', requestId: 'r1' });
  expect(container.textContent).toContain('gh auth status');
});

it('no chat, pedido de máquina com a lista caída não aparece', async () => {
  useSessions.setState({ byServer: [bucket('a', { error: 'offline' })] });
  await act(async () => { root.render(<SessionVaultRequests serverId="a" name="sessao" />); });
  expect(container.querySelector(`button[aria-label="${m.vault_app_session_approve({ entry: 'github' })}"]`)).toBeNull();
});

it('sem o identificador da máquina, o pedido guardado na dona do cofre aparece no chat e mostra a dona na folha', async () => {
  mocks.known = false;
  useSessions.setState({ vault: { b: { state: 'open', requests: [approveReq('r-other')] } }, byServer: [bucket('a'), bucket('b')] });
  const banner = m.vault_app_session_approve({ entry: 'github' });
  await act(async () => { root.render(<><SessionVaultRequests serverId="a" name="sessao" /><VaultRequestSheet /></>); });
  await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${banner}"]`)!.click(); });

  expect(useVaultTarget.getState().target).toEqual({ serverId: 'b', requestId: 'r-other' });
  expect(container.textContent).toContain(m.vault_app_owner_stored_in({ owner: 'b' }));
});

it('com vários pedidos na fila, mostra a posição e permite copiar e aprovar', async () => {
  useSessions.setState({
    vault: { a: { state: 'open', requests: [approveReq('q1'), approveReq('q2', { entry_name: 'npm' })] } },
    byServer: [bucket('a')],
  });
  await renderList([bucket('a')]);
  const notice = container.querySelector<HTMLElement>(`button[aria-label="${noticeTitle('a', 2)}"]`)!;
  expect(notice).not.toBeNull();
  expect(notice.textContent).toContain(m.vault_app_requests_waiting({ count: 2 }));

  await act(async () => { notice.click(); });
  expect(container.textContent).toContain(m.vault_app_queue_position({ current: 1, total: 2 }));

  await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${m.vault_app_copy_command()}"]`)!.click(); });
  expect(mocks.clipboardSet).toHaveBeenCalledWith('gh auth status');

  await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${m.vault_app_allow_action()}"]`)!.click(); });
  expect(mocks.answerVaultRequest).toHaveBeenCalledWith(expect.objectContaining({ id: 'a' }), 'q1', {
    interaction_id: 'i-q1',
    decision: 'allow',
  });
  expect(mocks.toastOk).toHaveBeenCalledWith(m.vault_app_allowed());
});

it('no pedido de senha nova (entry), colar preenche a senha e alternar para Só desta vez oculta Nome/Política', async () => {
  useSessions.setState({
    vault: { a: { state: 'open', requests: [entryReq('e-new')] } },
    byServer: [bucket('a')],
  });
  openVaultRequest({ serverId: 'a', requestId: 'e-new' });
  await act(async () => { root.render(<VaultRequestSheet />); });

  // No modo Guardar no cofre, o campo Nome aparece e o botão começa desabilitado sem senha.
  expect(container.querySelector(`textarea[aria-label="${m.vault_app_field_name()}"]`)).not.toBeNull();
  expect(container.querySelector<HTMLButtonElement>(`button[aria-label="${m.vault_app_save_and_send()}"]`)!.disabled).toBe(true);

  await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${m.vault_app_paste()}"]`)!.click(); });
  expect(mocks.clipboardGet).toHaveBeenCalledTimes(1);

  await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${m.vault_app_once()}"]`)!.click(); });
  expect(container.querySelector(`textarea[aria-label="${m.vault_app_field_name()}"]`)).toBeNull();
  expect(container.textContent).toContain(m.vault_app_once_hint());

  await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${m.vault_app_send_once()}"]`)!.click(); });
  expect(mocks.answerVaultRequest).toHaveBeenCalledWith(expect.objectContaining({ id: 'a' }), 'e-new', {
    interaction_id: 'i-e-new',
    decision: 'save',
    password: 'cf_live_pasted',
    keep: false,
    name: undefined,
    policy: undefined,
  });
  expect(mocks.toastOk).toHaveBeenCalledWith(m.vault_app_sent_once());
});

it('folha fechada não dispara useIdentities no boot', async () => {
  useSessions.setState({ byServer: [bucket('a')], servers: [bucket('a').server] });
  await act(async () => { root.render(<VaultRequestSheet />); });
  expect(mocks.useIdentities).not.toHaveBeenCalled();
});

it('SSE removendo o pedido antes do fim do morph verde (280 ms) não mostra pedido perdido e fecha limpo', async () => {
  vi.useFakeTimers();
  mocks.reducedMotion = false;
  useSessions.setState({
    vault: { a: { state: 'open', requests: [approveReq('race-1')] } },
    byServer: [bucket('a')],
  });
  mocks.answerVaultRequest.mockImplementation(async () => {
    // Simula o Rust publicando o evento SSE já sem o pedido antes de responder HTTP 204.
    useSessions.setState({ vault: { a: { state: 'open', requests: [] } } });
    return {};
  });
  openVaultRequest({ serverId: 'a', requestId: 'race-1' });
  await act(async () => { root.render(<VaultRequestSheet />); });

  await act(async () => { container.querySelector<HTMLElement>(`button[aria-label="${m.vault_app_allow_action()}"]`)!.click(); });

  expect(container.textContent).not.toContain(m.vault_err_pedido_perdido());
  expect(container.textContent).toContain(m.vault_app_allowed());

  await act(async () => { vi.advanceTimersByTime(300); });
  expect(useVaultTarget.getState().target).toBeNull();
});
