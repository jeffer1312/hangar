// @vitest-environment happy-dom
import React, { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ vault: new Map<string, string>() }));
vi.mock('expo-secure-store', () => ({
  getItemAsync: async (key: string) => mocks.vault.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => { mocks.vault.set(key, value); },
  deleteItemAsync: async (key: string) => { mocks.vault.delete(key); },
}));
vi.mock('expo-constants', () => ({ default: { deviceName: 'fixture-phone' } }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('./ConnectHero', () => ({ ConnectHero: () => null, ConnectMark: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(),
  TextInput: (p: { accessibilityLabel?: string; value?: string; onChangeText?: (t: string) => void }) =>
    <input aria-label={p.accessibilityLabel} value={p.value ?? ''} onChange={(e) => p.onChangeText?.(e.target.value)} />,
}));

import { CONNECT_SERVICE_URL, useConnect } from './connectStore';
import { ConnectLogin } from './ConnectLogin';
import * as m from '../../paraglide/messages';

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
let root: Root;
let el: HTMLDivElement;

const button = (label: string) => [...el.querySelectorAll('[role="button"]')].find((b) => b.getAttribute('aria-label') === label) as HTMLElement | undefined;
const disabled = (label: string) => {
  const target = button(label) as HTMLButtonElement | undefined;
  return !!target?.disabled || target?.getAttribute('aria-disabled') === 'true';
};
const click = async (label: string) => {
  expect(button(label), label).toBeTruthy();
  await act(async () => button(label)!.click());
};
async function type(label: string, value: string) {
  const input = el.querySelector(`input[aria-label="${label}"]`) as HTMLInputElement;
  expect(input, label).toBeTruthy();
  await act(async () => { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value); input.dispatchEvent(new Event('input', { bubbles: true })); });
}
const bodies = (path: string) => vi.mocked(fetch).mock.calls.filter(([input]) => new URL(String(input)).pathname === path)
  .map(([, init]) => JSON.parse(String(init?.body)));

beforeEach(() => {
  mocks.vault.clear();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized: vi.fn(), origin: null, createEventSource: () => { throw new Error('sem SSE'); } });
  useConnect.setState({ ...useConnect.getInitialState(), ready: true });
  vi.stubGlobal('fetch', vi.fn(async (input: string, init?: RequestInit) => {
    const { pathname } = new URL(input);
    if (pathname === '/v1/accounts') return json({ token: 'account-token' }, 201);
    if (pathname === '/v1/accounts/email' && init?.method === 'PUT') return new Response(null, { status: 202 });
    if (pathname === '/v1/devices' && init?.method === 'POST') return json({ device_id: 'ad1', device_secret: 'ad-secret' });
    if (pathname.startsWith('/v1/devices/')) return json({ status: 'pending' });
    return json([]);
  }));
  el = document.createElement('div');
  document.body.appendChild(el);
  root = createRoot(el);
});
afterEach(async () => {
  await act(async () => { await useConnect.getState().refreshDevices(); });
  await act(async () => root.unmount());
  el.remove();
  vi.unstubAllGlobals();
});

it('criar conta exige o e-mail, pede o código e, com "Depois", abre a conta como antes', async () => {
  await act(async () => root.render(<ConnectLogin initialMode="create" />));
  await type(m.connect_account_name(), 'acme');
  await type(m.login_senha(), 'long-password');
  expect(disabled(m.connect_sign_up()), 'sem e-mail não cria').toBe(true);
  await type(m.connect_email(), 'ana@example');
  expect(disabled(m.connect_sign_up()), 'e-mail sem domínio completo não cria').toBe(true);
  await type(m.connect_email(), 'ana@example.com');
  expect(disabled(m.connect_sign_up())).toBe(false);

  await click(m.connect_sign_up());
  await vi.waitFor(() => expect(el.textContent).toContain(m.connect_email_code_hint({ email: 'ana@example.com' })));
  expect(bodies('/v1/accounts')).toEqual([{ name: 'acme', password: 'long-password', email: 'ana@example.com' }]);
  expect(useConnect.getState().account, 'a conta só abre depois da etapa do código').toBeNull();

  // Reenviar repete a troca com a senha digitada na criação.
  await click(m.connect_email_resend());
  await vi.waitFor(() => expect(bodies('/v1/accounts/email')).toEqual([{ name: 'acme', password: 'long-password', email: 'ana@example.com' }]));

  await click(m.connect_email_later());
  await vi.waitFor(() => expect(useConnect.getState().account).toEqual({ serviceUrl: CONNECT_SERVICE_URL, token: 'account-token', name: 'acme' }));
});
