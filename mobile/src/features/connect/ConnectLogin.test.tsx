// @vitest-environment happy-dom
import React, { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, type Server } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ vault: new Map<string, string>(), replace: vi.fn() }));
vi.mock('expo-secure-store', () => ({
  getItemAsync: async (key: string) => mocks.vault.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => { mocks.vault.set(key, value); },
  deleteItemAsync: async (key: string) => { mocks.vault.delete(key); },
}));
vi.mock('expo-constants', () => ({ default: { deviceName: 'fixture-phone' } }));
vi.mock('expo-router', () => ({ useFocusEffect: () => {}, useRouter: () => ({ push: vi.fn(), replace: mocks.replace }) }));
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(),
  TextInput: (p: { accessibilityLabel?: string; value?: string; editable?: boolean; onChangeText?: (t: string) => void }) =>
    <input aria-label={p.accessibilityLabel} disabled={p.editable === false} value={p.value ?? ''} onChange={(e) => p.onChangeText?.(e.target.value)} />,
}));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('./ConnectHero', () => ({
  ConnectHero: ({ onLogin }: { onLogin: () => void }) => <button aria-label="fixture-login" onClick={onLogin} />,
  ConnectMark: () => null,
}));
vi.mock('expo-blur', () => ({ BlurView: ({ children }: { children: ReactNode }) => children }));
vi.mock('expo-glass-effect', () => ({ GlassView: ({ children }: { children: ReactNode }) => children, isLiquidGlassAvailable: () => false }));
vi.mock('react-native-keyboard-controller', () => ({
  KeyboardAwareScrollView: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  KeyboardAvoidingView: ({ children }: { children: ReactNode }) => <div>{children}</div>,
}));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: ReactNode }) => <div>{children}</div> }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, getNumber: () => undefined, getBoolean: () => undefined, set: () => {}, remove: () => {} }) }));

import { useServers } from '../../stores/servers';
import { CONNECT_SERVICE_URL, useConnect } from './connectStore';
import { ConnectLogin } from './ConnectLogin';
import * as m from '@hangar/core/src/paraglide/messages';

const notebook: Server = { id: 'g1', label: 'notebook', baseUrl: 'https://notebook.acme.hangar.dev.br', token: 'guest-token' };
const desktop: Server = { id: 'g2', label: 'desktop', baseUrl: 'https://desktop.acme.hangar.dev.br', token: 'guest-token-2' };
let root: Root;
let el: HTMLDivElement;
const button = (label: string) => [...el.querySelectorAll('[role="button"], button')].find((b) => b.getAttribute('aria-label') === label) as HTMLElement | undefined;
const click = async (label: string) => {
  const target = button(label);
  expect(target, label).toBeTruthy();
  await act(async () => target!.click());
};
const disabled = (label: string) => {
  const target = button(label) as HTMLButtonElement | undefined;
  return !!target?.disabled || target?.getAttribute('aria-disabled') === 'true';
};
async function type(label: string, value: string) {
  const input = el.querySelector(`input[aria-label="${label}"]`) as HTMLInputElement;
  expect(input, label).toBeTruthy();
  await act(async () => { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value); input.dispatchEvent(new Event('input', { bubbles: true })); });
}
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const bodies = (path: string) => vi.mocked(fetch).mock.calls.filter(([input]) => new URL(String(input)).pathname === path)
  .map(([, init]) => JSON.parse(String(init?.body)));

beforeEach(async () => {
  mocks.vault.clear();
  mocks.replace.mockReset();
  mocks.vault.set('cp_servers_v1', JSON.stringify({ servers: [], activeId: null }));
  await useServers.getState().load();
  useConnect.setState({ ...useConnect.getInitialState(), ready: true });
  el = document.createElement('div');
  document.body.appendChild(el);
  root = createRoot(el);
});
afterEach(async () => {
  await act(async () => root.unmount());
  el.remove();
});

describe('entrar pela tela do Connect', () => {
  it('nome de convidada entra como na tela inicial e escolhe as máquinas', async () => {
    const signIn = vi.fn(async () => {});
    const signInAnywhere = vi.fn(async () => ({ kind: 'guest' as const, host: 'notebook.acme.hangar.dev.br', servers: [notebook, desktop] }));
    useConnect.setState({ signIn, signInAnywhere });
    await act(async () => root.render(<ConnectLogin />));
    await click('fixture-login');
    await type(m.login_account_or_user(), 'ana@casa');
    await type(m.login_senha(), 'fixture-right');
    await click(m.login_entrar());
    expect(signInAnywhere).toHaveBeenCalledWith('ana@casa', 'fixture-right');
    expect(signIn).not.toHaveBeenCalled();
    const desktopRow = el.querySelector('[role="checkbox"][aria-label="desktop"]') as HTMLElement;
    expect(desktopRow).toBeTruthy();
    await act(async () => desktopRow.click());
    await click(m.login_guest_enter_one());
    expect(useServers.getState().servers.map((s) => s.label)).toEqual(['notebook']);
    expect(mocks.replace).toHaveBeenCalledWith('/');
  });
});

describe('sair e voltar', () => {
  it('nome e e-mail digitados voltam com a tela; a senha não', async () => {
    await act(async () => root.render(<ConnectLogin initialMode="create" />));
    await type(m.connect_account_name(), 'acme');
    await type(m.connect_email(), 'ana@example.com');
    await type(m.login_senha(), 'long-password');
    await act(async () => root.unmount());
    root = createRoot(el);
    await act(async () => root.render(<ConnectLogin initialMode="create" />));
    const value = (label: string) => (el.querySelector(`input[aria-label="${label}"]`) as HTMLInputElement).value;
    expect(value(m.connect_account_name())).toBe('acme');
    expect(value(m.connect_email())).toBe('ana@example.com');
    expect(value(m.login_senha())).toBe('');
  });

  it('a conta aberta não deixa o nome digitado para a próxima pessoa', async () => {
    useConnect.setState({ signInAnywhere: vi.fn(async () => {
      useConnect.setState({ account: { serviceUrl: CONNECT_SERVICE_URL, token: 'fixture-token', name: 'ana' } });
      return { kind: 'account' as const };
    }) } as never);
    await act(async () => root.render(<ConnectLogin />));
    await click('fixture-login');
    await type(m.login_account_or_user(), 'ana');
    await type(m.login_senha(), 'fixture-right');
    await click(m.login_entrar());
    await act(async () => root.unmount());
    root = createRoot(el);
    await act(async () => root.render(<ConnectLogin />));
    await click('fixture-login');
    expect((el.querySelector(`input[aria-label="${m.login_account_or_user()}"]`) as HTMLInputElement).value).toBe('');
  });

  it('a conta aberta que termina de entrar depois de sair dela não apaga o próximo formulário', async () => {
    let devicesRead: () => void = () => {};
    useConnect.setState({ signInAnywhere: vi.fn(async () => {
      useConnect.setState({ account: { serviceUrl: CONNECT_SERVICE_URL, token: 'fixture-token', name: 'ana' } });
      // A leitura dos aparelhos depois de publicar a conta ainda não terminou.
      await new Promise<void>((resolve) => { devicesRead = resolve; });
      return { kind: 'account' as const };
    }) } as never);
    await act(async () => root.render(<ConnectLogin />));
    await click('fixture-login');
    await type(m.login_account_or_user(), 'ana');
    await type(m.login_senha(), 'fixture-right');
    await click(m.login_entrar());
    await act(async () => root.unmount());

    // Saiu da conta e começou a entrar com outra.
    useConnect.setState({ account: null });
    root = createRoot(el);
    await act(async () => root.render(<ConnectLogin />));
    await click('fixture-login');
    await type(m.login_account_or_user(), 'bia');
    await act(async () => devicesRead());
    expect((el.querySelector(`input[aria-label="${m.login_account_or_user()}"]`) as HTMLInputElement).value).toBe('bia');
  });
});

describe('criar conta pela tela do Connect', () => {
  beforeEach(() => {
    configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized: vi.fn(), origin: null, createEventSource: () => { throw new Error('sem SSE'); } });
    vi.stubGlobal('fetch', vi.fn(async (input: string, init?: RequestInit) => {
      const { pathname } = new URL(input);
      if (pathname === '/v1/accounts') return json({ token: 'account-token' }, 201);
      if (pathname === '/v1/accounts/email' && init?.method === 'PUT') return new Response(null, { status: 202 });
      if (pathname === '/v1/devices' && init?.method === 'POST') return json({ device_id: 'ad1', device_secret: 'ad-secret' });
      if (pathname.startsWith('/v1/devices/')) return json({ status: 'pending' });
      return json([]);
    }));
  });
  afterEach(async () => {
    await act(async () => { await useConnect.getState().refreshDevices(); });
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
});
