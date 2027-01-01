// @vitest-environment happy-dom
import { act, createElement, forwardRef, useEffect, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const calls = vi.hoisted(() => ({ accept: vi.fn(), list: vi.fn(), complete: vi.fn(), pairBody: null as unknown, rows: [] as unknown[] }));
const server = { id: 'server-a', label: 'Notebook', baseUrl: 'https://a.local', token: 'token-a' };
const invite = {
  id: 'inv-1', org_slug: 'empresa-exemplo', org_name: 'Empresa Exemplo', kind: 'pair', from_account: 'ana', from_display_name: 'Ana Souza',
  to_account: 'voce', to_display_name: null, level: 'view', session_name: 'revisao-api', note: null, created_at: 0, expires_at: 0,
  from_avatar_url: null, from_avatar_version: 0,
};

vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  ScrollView: ({ children }: { children: ReactNode }) => createElement('div', { 'data-testid': 'scroll' }, children),
  TextInput: (props: { value?: string; placeholder?: string; onChangeText?: (value: string) => void }) => createElement('textarea', {
    value: props.value, 'aria-label': props.placeholder,
    onInput: (event: { currentTarget: { value: string } }) => props.onChangeText?.(event.currentTarget.value),
  }),
}));
vi.mock('../../ui/Sheet', () => ({ Sheet: forwardRef(function Sheet({ open, children }: { open: boolean; children: ReactNode }, _ref) {
  return open ? createElement('div', null, children) : null;
}) }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: ReactNode }) => createElement('div', null, children) }));
vi.mock('expo-router', () => ({ useRouter: () => ({ push: vi.fn(), replace: vi.fn() }) }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../../ui/haptics', () => ({ haptic: { success: vi.fn() } }));
vi.mock('../../ui/notify', () => ({ notify: vi.fn() }));
vi.mock('./OrgPhoto', () => ({ OrgPhoto: () => null }));
vi.mock('../pair/PairInviteSheet', () => ({ LevelChoice: () => null }));
vi.mock('../../stores/servers', () => ({
  useServers: Object.assign((selector: (state: { servers: typeof server[]; active: () => typeof server }) => unknown) =>
    selector({ servers: [server], active: () => server }), { getState: () => ({ servers: [server], active: () => server }) }),
}));
vi.mock('../../stores/sessions', () => ({ useSessions: (selector: (state: { rows: unknown[] }) => unknown) => selector({ rows: calls.rows }) }));
// O formulário da nova sessão é provado no próprio teste; aqui ele só entrega o pedido montado.
vi.mock('../create/CreateSessionSheet', () => ({
  CreateSessionSheet: ({ layout, initial, onPairBody, pairName }: { layout: string; initial: { server: string }; onPairBody: (body: unknown) => void; pairName?: string }) => {
    useEffect(() => { onPairBody(calls.pairBody); }, [onPairBody]);
    return createElement('div', { 'data-testid': 'pair-form', 'data-layout': layout, 'data-server': initial.server, 'data-pair-name': pairName ?? '' });
  },
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  acceptOrgPairInvite: calls.accept,
  listOrgSessionInvites: calls.list,
  completeOrgSessionInvite: calls.complete,
}));

import { toast } from '../../ui/Toast';
import { CompanyInvitesSheet, CONNECT_OFF_RECHECK_MS, shouldPollCompanyInvites, useCompanyInvites } from './CompanyInvites';

let container: HTMLDivElement;
let root: ReturnType<typeof createRoot>;

beforeEach(async () => {
  calls.accept.mockReset().mockResolvedValue({ complete_pending: false });
  calls.list.mockReset().mockResolvedValue({ received: [invite], sent: [] });
  calls.complete.mockReset().mockResolvedValue(undefined);
  calls.rows = [];
  calls.pairBody = { provider: 'codex', codex_account: 'work', cwd: '/r/app', remember_provider: true };
  useCompanyInvites.setState({ open: true, status: 'ready', received: [invite as never], sent: [], sourceServer: server as never, serverKey: 'k', recoveryKey: 'r' });
  container = document.createElement('div');
  root = createRoot(container);
  await act(async () => root.render(createElement(CompanyInvitesSheet)));
});
afterEach(async () => { await act(async () => root.unmount()); });

const buttons = () => [...container.querySelectorAll<HTMLElement>('[role="button"], button')];
const press = async (text: string) => {
  const target = buttons().find((b) => b.textContent?.trim() === text);
  if (!target) throw new Error(`sem botão: ${text}`);
  await act(async () => target.click());
};
const typeName = async (value: string) => {
  const field = container.querySelector<HTMLTextAreaElement>('textarea')!;
  await act(async () => {
    const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), 'value')!.set!;
    setter.call(field, value);
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
};

it('nova sessão no aceite de par manda o pedido das escolhas da nova sessão, com o nome do campo, à máquina da caixa', async () => {
  const { company_inbox_respond_pair, company_inbox_open_new, company_inbox_confirm_pair } = await import('@hangar/core/src/paraglide/messages');
  await press(company_inbox_respond_pair());
  await press(company_inbox_open_new());
  const form = container.querySelector('[data-testid="pair-form"]')!;
  expect(form.getAttribute('data-layout')).toBe('pair');
  expect(form.getAttribute('data-server')).toBe('server-a');
  await typeName('revisao-api');
  await press(company_inbox_confirm_pair());
  expect(calls.accept).toHaveBeenCalledWith(server, 'inv-1', {
    new_session: { provider: 'codex', codex_account: 'work', cwd: '/r/app', remember_provider: true, name: 'revisao-api' },
    level: 'view',
  });
});

it('sessão aberta: nenhuma vem marcada, e Parear agora fica fora da rolagem esperando a escolha', async () => {
  calls.rows = ['api', 'web'].map((name) => ({ serverId: 'server-a', serverLabel: 'Notebook', name, state: 'idle' }));
  await act(async () => root.render(createElement(CompanyInvitesSheet)));
  const { company_inbox_respond_pair, company_inbox_confirm_pair } = await import('@hangar/core/src/paraglide/messages');
  await press(company_inbox_respond_pair());
  const scroll = container.querySelector('[data-testid="scroll"]')!;
  expect(scroll.textContent).toContain('web');
  expect(scroll.textContent).not.toContain(company_inbox_confirm_pair());
  await press(company_inbox_confirm_pair());
  expect(calls.accept).not.toHaveBeenCalled();
  await press('web');
  await press(company_inbox_confirm_pair());
  expect(calls.accept).toHaveBeenCalledWith(server, 'inv-1', { session: 'web', level: 'view' });
});

it('endereço que não abre de fora fica explicado na folha e oferece tentar de novo com o mesmo convite', async () => {
  calls.accept.mockRejectedValueOnce(Object.assign(new Error('sem certificado'), { code: 'share_reach_failed' }));
  const { company_inbox_respond_pair, company_inbox_open_new, company_inbox_confirm_pair, share_reach_retry } = await import('@hangar/core/src/paraglide/messages');
  await press(company_inbox_respond_pair());
  await press(company_inbox_open_new());
  await typeName('revisao-api');
  await press(company_inbox_confirm_pair());
  expect(container.querySelector('[role="alert"]')?.textContent).toBe('sem certificado');
  await press(share_reach_retry());
  expect(calls.accept).toHaveBeenCalledTimes(2);
});

it('folha fechada no meio do aceite: a recusa chega como aviso e a folha reabre nela', async () => {
  let refuse!: (error: Error) => void;
  calls.accept.mockReturnValueOnce(new Promise((_, reject) => { refuse = reject; }));
  const { company_inbox_respond_pair, company_inbox_open_new, company_inbox_confirm_pair } = await import('@hangar/core/src/paraglide/messages');
  await press(company_inbox_respond_pair());
  await press(company_inbox_open_new());
  await typeName('revisao-api');
  await press(company_inbox_confirm_pair());
  await act(async () => useCompanyInvites.setState({ open: false }));
  await act(async () => refuse(Object.assign(new Error('sem certificado'), { code: 'share_reach_failed' })));
  expect(toast.erro).toHaveBeenCalledWith('sem certificado');
  await act(async () => useCompanyInvites.setState({ open: true }));
  expect(container.querySelector('[role="alert"]')?.textContent).toBe('sem certificado');
});

it('sem o pedido das escolhas pronto, Parear agora não manda nada', async () => {
  calls.pairBody = null;
  const { company_inbox_respond_pair, company_inbox_open_new, company_inbox_confirm_pair } = await import('@hangar/core/src/paraglide/messages');
  await press(company_inbox_respond_pair());
  await press(company_inbox_open_new());
  await typeName('revisao-api');
  await press(company_inbox_confirm_pair());
  expect(calls.accept).not.toHaveBeenCalled();
});

it('o formulário recebe o nome do aceite, de onde sai a branch automática, e o pedido vai como ele montou', async () => {
  calls.pairBody = { provider: 'claude', cwd: '/r/app', new_branch: true, base: 'main', branch: 'Revisao-API' };
  const { company_inbox_respond_pair, company_inbox_open_new, company_inbox_confirm_pair } = await import('@hangar/core/src/paraglide/messages');
  await press(company_inbox_respond_pair());
  await press(company_inbox_open_new());
  await typeName('Revisão API');
  expect(container.querySelector('[data-testid="pair-form"]')!.getAttribute('data-pair-name')).toBe('Revisão API');
  await press(company_inbox_confirm_pair());
  expect(calls.accept).toHaveBeenCalledWith(server, 'inv-1', {
    new_session: { provider: 'claude', cwd: '/r/app', new_branch: true, base: 'main', branch: 'Revisao-API', name: 'Revisão API' },
    level: 'view',
  });
});

it('espaça o poll de convites para 10 min quando o Connect está desligado ou não reconhece a máquina', async () => {
  expect(shouldPollCompanyInvites(null)).toBe(true);
  expect(shouldPollCompanyInvites(20_000)).toBe(false);
  expect(shouldPollCompanyInvites(CONNECT_OFF_RECHECK_MS - 1)).toBe(false);
  expect(shouldPollCompanyInvites(CONNECT_OFF_RECHECK_MS)).toBe(true);

  await act(async () => root.unmount());
  useCompanyInvites.setState({ open: false });
  vi.useFakeTimers();
  try {
    calls.list.mockReset().mockRejectedValue(Object.assign(new Error('409'), { status: 409, code: 'connect_not_linked' }));
    root = createRoot(container);
    await act(async () => root.render(createElement(CompanyInvitesSheet)));
    expect(calls.list).toHaveBeenCalledTimes(1);

    // Dentro dos 10 min não repete o pedido a cada 20 s.
    await act(async () => { await vi.advanceTimersByTimeAsync(CONNECT_OFF_RECHECK_MS - 20_000); });
    expect(calls.list).toHaveBeenCalledTimes(1);

    // Após 10 min confere novamente uma vez.
    await act(async () => { await vi.advanceTimersByTimeAsync(20_000); });
    expect(calls.list).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});
