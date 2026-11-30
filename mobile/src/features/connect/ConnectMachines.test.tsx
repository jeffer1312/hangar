// @vitest-environment happy-dom
import React, { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi, installCode, type ConnectMachine, type Server } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ vault: new Map<string, string>(), prefs: new Map<string, number>() }));
vi.mock('expo-secure-store', () => ({
  getItemAsync: async (key: string) => mocks.vault.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => { mocks.vault.set(key, value); },
  deleteItemAsync: async (key: string) => { mocks.vault.delete(key); },
}));
vi.mock('expo-constants', () => ({ default: { deviceName: 'fixture-phone' } }));
vi.mock('expo-router', () => ({ useFocusEffect: () => {}, useRouter: () => ({ push: vi.fn(), replace: vi.fn() }) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('./ConnectHero', () => ({ ConnectMark: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('expo-blur', () => ({ BlurView: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('expo-glass-effect', () => ({ GlassView: ({ children }: { children: React.ReactNode }) => children, isLiquidGlassAvailable: () => false }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getNumber: (key: string) => mocks.prefs.get(key), set: (key: string, value: number) => { mocks.prefs.set(key, value); },
  getString: () => undefined, getBoolean: () => undefined, remove: () => {} }) }));
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(),
  TextInput: (p: { accessibilityLabel?: string; value?: string; onChangeText?: (t: string) => void }) =>
    <input aria-label={p.accessibilityLabel} value={p.value ?? ''} onChange={(e) => p.onChangeText?.(e.target.value)} />,
}));

import { useServers } from '../../stores/servers';
import { CONNECT_SERVICE_URL, useConnect } from './connectStore';
import { ConnectMachines } from './ConnectMachines';
import * as m from '../../paraglide/messages';

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const machine = (id: string): Server => ({ id, label: id, baseUrl: `https://${id}.acme.hangar.dev.br`, token: 't', credential: 'device', deviceId: `dev-${id}` });
const pc3: ConnectMachine = { machine_id: 'pc3', name: 'pc3', host: 'pc3.acme.hangar.dev.br', online: true };
let root: Root;
let el: HTMLDivElement;
let machinesFail = true;
let machineList: ConnectMachine[] = [];
// Status deste aparelho (`ad1`) na conta e a lista de aparelhos dela.
let deviceStatus = 'pending';
let accountRows: unknown[] = [];
// `null`: serviço sem as rotas de e-mail.
let emailState: { email: string | null; pending: string | null } | null = { email: 'acme@example.com', pending: null };
// Relógio fixo: a linha calcula "pediu há" a partir dele; o pedido chegou dois minutos antes.
const CREATED_AT = 1_794_000_000;
const NOW = new Date((CREATED_AT + 120) * 1000);
const row = (device_id: string, name: string, status: string) => ({ device_id, name, status, created_at: CREATED_AT, approved_at: null, revoked_at: null });

const button = (label: string) => [...el.querySelectorAll('[role="button"]')].find((b) => b.getAttribute('aria-label') === label) as HTMLButtonElement | undefined;
const checkRow = (label: string) => {
  const found = el.querySelector(`[role="checkbox"][aria-label="${label}"]`) as HTMLButtonElement | null;
  expect(found, label).toBeTruthy();
  return found!;
};
const serviceCalls = () => vi.mocked(fetch).mock.calls.map(([input, init]) => ({ url: new URL(String(input)), method: init?.method ?? 'GET',
  device: new Headers(init?.headers).get('X-Hangar-Device') }));

beforeEach(async () => {
  mocks.vault.clear();
  mocks.vault.set('cp_servers_v1', JSON.stringify({ servers: [machine('pc1'), machine('pc2')], activeId: 'pc1' }));
  mocks.vault.set('cp_connect_device_v1', JSON.stringify({ name: 'acme', serviceUrl: CONNECT_SERVICE_URL, id: 'ad1', secret: 'ad-secret' }));
  await useServers.getState().load();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized: vi.fn(), origin: null, createEventSource: () => { throw new Error('sem SSE'); } });
  useConnect.setState({ ...useConnect.getInitialState(), ready: true, account: { name: 'acme', token: 'account-token', serviceUrl: CONNECT_SERVICE_URL } });
  // Só o Date: as esperas e os pedidos do teste seguem no relógio de verdade.
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(NOW);
  machinesFail = true;
  machineList = [];
  deviceStatus = 'pending';
  accountRows = [];
  emailState = { email: 'acme@example.com', pending: null };
  mocks.prefs.clear();
  vi.stubGlobal('fetch', vi.fn(async (input: string, init?: RequestInit) => {
    const url = new URL(input);
    if (url.origin !== CONNECT_SERVICE_URL) return json({});
    if (url.pathname === '/v1/machines') {
      if (machinesFail) throw new TypeError('network');
      return json(machineList);
    }
    if (url.pathname === '/v1/devices') return json(accountRows);
    if (url.pathname === '/v1/accounts/email' && init?.method === 'PUT') {
      emailState = { email: emailState?.email ?? null, pending: JSON.parse(String(init.body)).email };
      return new Response(null, { status: 202 });
    }
    if (url.pathname === '/v1/accounts/email') return emailState ? json(emailState) : json({}, 404);
    if (url.pathname === '/v1/accounts/email/confirm') {
      emailState = { email: emailState?.pending ?? null, pending: null };
      return new Response(null, { status: 204 });
    }
    if (url.pathname === '/v1/devices/ad1') return json({ status: deviceStatus });
    if (init?.method === 'DELETE') return new Response(null, { status: 204 });
    return json({ status: 'approved' });
  }));
  el = document.createElement('div');
  document.body.appendChild(el);
  root = createRoot(el);
});
afterEach(async () => {
  // A leitura do aparelho em voo é do store, que sobrevive ao teste: termina antes do próximo.
  await act(async () => { await useConnect.getState().refreshDevices(); });
  await act(async () => root.unmount());
  el.remove();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const render = () => act(async () => root.render(<ConnectMachines onDone={() => {}} />));

it('lista de máquinas com erro mostra "Tentar de novo", que relê a lista', async () => {
  await render();
  const retry = button(m.mobile_machines_retry());
  expect(retry, 'tentar de novo à mostra').toBeTruthy();
  machinesFail = false;
  await act(async () => retry!.click());
  await vi.waitFor(() => expect(button(m.mobile_machines_retry())).toBeUndefined());
  expect(el.textContent).toContain(m.connect_machines_empty());
});

it('pendente mostra "Liberar este celular" com o código deste aparelho e não deixa pedir entrada', async () => {
  machinesFail = false;
  machineList = [pc3];
  mocks.vault.set('cp_connect_install_id_v1', 'a'.repeat(32));
  await render();
  await vi.waitFor(() => expect(el.textContent).toContain(m.connect_release_title()));
  expect(el.textContent).toContain(m.connect_release_waiting());
  await vi.waitFor(() => expect(el.textContent).toContain(installCode('a'.repeat(32))));
  const pc3Row = checkRow('pc3');
  expect(pc3Row.disabled || pc3Row.getAttribute('aria-disabled') === 'true').toBe(true);
  expect(button(m.login_guest_enter_one())).toBeUndefined();
  expect(el.textContent).not.toContain(m.connect_account_devices());
});

it('liberado, as ligadas vêm marcadas, a desligada não marca, e Entrar pede só as marcadas', async () => {
  deviceStatus = 'approved';
  machinesFail = false;
  const pc4: ConnectMachine = { machine_id: 'pc4', name: 'pc4', host: 'pc4.acme.hangar.dev.br', online: true };
  const pc5: ConnectMachine = { machine_id: 'pc5', name: 'pc5', host: 'pc5.acme.hangar.dev.br', online: false };
  machineList = [pc3, pc4, pc5];
  await render();
  await vi.waitFor(() => expect(button(m.login_guest_enter_many({ n: '2' }))).toBeTruthy());
  expect(checkRow('pc3').getAttribute('aria-checked')).toBe('true');
  expect(checkRow('pc4').getAttribute('aria-checked')).toBe('true');
  expect(checkRow('pc5').getAttribute('aria-checked')).toBe('false');
  expect(el.textContent).toContain(m.connect_machine_off_now());
  // Nada é pedido antes do toque.
  expect(serviceCalls().some((call) => /^\/v1\/machines\/\w+\/devices$/.test(call.url.pathname))).toBe(false);

  await act(async () => checkRow('pc4').click());
  const enter = button(m.login_guest_enter_one());
  expect(enter, 'o botão conta só as marcadas').toBeTruthy();
  await act(async () => enter!.click());
  await vi.waitFor(() => expect(serviceCalls().filter((call) => /^\/v1\/machines\/\w+\/devices$/.test(call.url.pathname))
    .map((call) => call.url.pathname)).toEqual(['/v1/machines/pc3/devices']));
});

it('o pendente da lista de aparelhos mostra o mesmo código do celular que pediu', async () => {
  deviceStatus = 'approved';
  const code = installCode('b'.repeat(32));
  accountRows = [row('ad1', 'iPhone', 'approved'), { ...row('ad2', 'Pixel', 'pending'), install_code: code }];
  await render();
  await vi.waitFor(() => expect(button('Pixel')).toBeTruthy());
  expect(el.textContent).toContain(m.connect_account_device_asked_code({ code, when: m.tempo_min_atras({ n: 2 }) }));
});

it('liberado lista os aparelhos da conta, e o pendente se libera pelo alerta, com a credencial deste aparelho', async () => {
  deviceStatus = 'approved';
  accountRows = [row('ad1', 'iPhone', 'approved'), row('ad2', 'Pixel', 'pending'), row('ad3', 'Moto', 'approved'), row('ad4', 'fixture-gone', 'revoked')];
  let release: (() => void) | undefined;
  const { Alert } = await import('react-native');
  const alert = vi.spyOn(Alert, 'alert').mockImplementation((_t, _b, buttons) => {
    release = (buttons as { onPress?: () => void }[] | undefined)?.[2]?.onPress;
  });
  await render();
  await vi.waitFor(() => expect(button('Pixel')).toBeTruthy());
  expect(el.textContent).toContain(m.connect_account_device_asked({ when: m.tempo_min_atras({ n: 2 }) }));
  expect(button('Moto')).toBeTruthy();
  expect(el.textContent).toContain('fixture-phone');
  expect(el.textContent).not.toContain('fixture-gone');

  await act(async () => button('Pixel')!.click());
  await act(async () => release!());

  await vi.waitFor(() => expect(serviceCalls().filter((call) => call.url.pathname === '/v1/devices/ad2/approve')
    .map((call) => `${call.method} ${call.device}`)).toEqual(['POST ad1']));
  alert.mockRestore();
});

async function type(label: string, value: string) {
  const input = el.querySelector(`input[aria-label="${label}"]`) as HTMLInputElement;
  expect(input, label).toBeTruthy();
  await act(async () => { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value); input.dispatchEvent(new Event('input', { bubbles: true })); });
}
const remount = async () => {
  await act(async () => root.unmount());
  root = createRoot(el);
  await render();
};

it('sem e-mail confirmado mostra o aviso, e "Depois" o esconde por sete dias', async () => {
  emailState = { email: null, pending: null };
  await render();
  await vi.waitFor(() => expect(el.textContent).toContain(m.connect_email_banner()));
  expect(button(m.connect_email_add())).toBeTruthy();

  await act(async () => button(m.connect_email_later())!.click());
  expect(el.textContent).not.toContain(m.connect_email_banner());
  await remount();
  expect(el.textContent).not.toContain(m.connect_email_banner());

  vi.setSystemTime(new Date(NOW.getTime() + 8 * 24 * 60 * 60_000));
  await remount();
  expect(el.textContent).toContain(m.connect_email_banner());
});

it('trocar o e-mail pede a senha atual e confirma pelo código', async () => {
  await render();
  await vi.waitFor(() => expect(el.textContent).toContain('acme@example.com'));
  expect(el.textContent).not.toContain(m.connect_email_banner());

  await act(async () => button(m.connect_email_change())!.click());
  await type(m.connect_email(), 'new@example.com');
  await type(m.connect_email_current_password(), 'long-password');
  const send = [...el.querySelectorAll('[role="button"]')].filter((b) => b.getAttribute('aria-label') === m.connect_email_change()).at(-1) as HTMLElement;
  await act(async () => send.click());
  await vi.waitFor(() => expect(el.textContent).toContain(m.connect_email_code_hint({ email: 'new@example.com' })));
  await type(m.connect_email_code(), '123456');
  await act(async () => button(m.comum_confirmar())!.click());

  await vi.waitFor(() => expect(el.textContent).toContain(m.connect_email_confirmed()));
  await vi.waitFor(() => expect(el.textContent).toContain('new@example.com'));
  const bodies = vi.mocked(fetch).mock.calls.filter(([input, init]) => new URL(String(input)).pathname.startsWith('/v1/accounts/email') && init?.body)
    .map(([, init]) => JSON.parse(String(init!.body)));
  expect(bodies).toEqual([{ name: 'acme', password: 'long-password', email: 'new@example.com' }, { name: 'acme', code: '123456' }]);
});

it('serviço sem as rotas de e-mail não mostra e-mail, aviso nem erro', async () => {
  emailState = null;
  await render();
  await vi.waitFor(() => expect(useConnect.getState().emailSupported).toBe(false));
  expect(button(m.connect_email_add())).toBeUndefined();
  expect(button(m.connect_email_change())).toBeUndefined();
  expect(el.textContent).not.toContain(m.connect_email_banner());
  expect(el.textContent).not.toContain(m.connect_email());
  expect(el.textContent).not.toContain(m.mobile_machines_invalid_response());
});
