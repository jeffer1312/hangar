// @vitest-environment happy-dom
import React, { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, installCode, type ConnectMachine, type Server } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ vault: new Map<string, string>(), prefs: new Map<string, number | boolean>(), sheetEvents: [] as string[],
  push: vi.fn(), replace: vi.fn(), share: vi.fn(async () => ({})) }));
vi.mock('expo-secure-store', () => ({
  getItemAsync: async (key: string) => mocks.vault.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => { mocks.vault.set(key, value); },
  deleteItemAsync: async (key: string) => { mocks.vault.delete(key); },
}));
vi.mock('expo-constants', () => ({ default: { deviceName: 'fixture-phone' } }));
// A fronteira nativa do iPhone: os módulos do binário e a folha da Apple.
const ios = vi.hoisted(() => ({ modules: {} as Record<string, unknown> }));
vi.mock('expo', () => ({ requireOptionalNativeModule: (name: string) => ios.modules[name] ?? null }));
vi.mock('expo-apple-authentication', () => ({
  AppleAuthenticationScope: { FULL_NAME: 0, EMAIL: 1 },
  signInAsync: async () => ({ identityToken: 'id-token', authorizationCode: 'auth-code', email: null }),
}));
vi.mock('expo-router', async () => {
  const { useEffect } = await import('react');
  return { useFocusEffect: (effect: () => () => void) => useEffect(effect, [effect]), useRouter: () => ({ push: mocks.push, replace: mocks.replace }) };
});
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
// Como a nativa: `open={false}` fecha a folha e avisa `onDismiss`; desmontar aberta não avisa nada.
vi.mock('../../ui/Sheet', async () => {
  const { useEffect } = await import('react');
  return { Sheet: ({ children, open, onDismiss }: { children: React.ReactNode; open?: boolean; onDismiss?: () => void }) => {
    useEffect(() => { if (open === false) { mocks.sheetEvents.push('sheet-dismissed'); onDismiss?.(); } }, [open]);
    return open === false ? null : children;
  } };
});
vi.mock('./ConnectHero', () => ({ ConnectMark: () => null }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('expo-blur', () => ({ BlurView: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('expo-glass-effect', () => ({ GlassView: ({ children }: { children: React.ReactNode }) => children, isLiquidGlassAvailable: () => false }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getNumber: (key: string) => mocks.prefs.get(key), set: (key: string, value: number | boolean) => { mocks.prefs.set(key, value); },
  getString: () => undefined, getBoolean: (key: string) => mocks.prefs.get(key), remove: (key: string) => { mocks.prefs.delete(key); } }) }));
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(), Share: { share: mocks.share },
  TextInput: (p: { accessibilityLabel?: string; value?: string; onChangeText?: (t: string) => void }) =>
    <input aria-label={p.accessibilityLabel} value={p.value ?? ''} onChange={(e) => p.onChangeText?.(e.target.value)} />,
}));

import { useServers } from '../../stores/servers';
import { loadAppleLogin } from './appleLogin';
import { CONNECT_SERVICE_URL, useConnect } from './connectStore';
import { ConnectMachines } from './ConnectMachines';
import { hasDemo } from '../../net/demo';
import { useAnchors } from '../tour/anchors';
import { haptic } from '../../ui/haptics';
import * as m from '@hangar/core/src/paraglide/messages';
import { setFieldValue } from '../../tests/dom';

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
// Status da remoção de computador no serviço; 204 tira o computador da lista.
let removeStatus = 204;
let devicesFail = false;
// Senha que o serviço aceita para excluir a conta; `deletedWith` guarda a que chegou.
const ACCOUNT_PASSWORD = 'senha-da-conta';
let deletedWith: string | null = null;
let deleteSessionDead = false;
// E-mail do Google que o serviço diz abrir outra conta.
let googleTaken = '';
type Settings = { require_approval: boolean; has_password: boolean; google_available?: boolean; google?: { email: string; removable: boolean } | null;
  apple_available?: boolean; apple?: { email: string; removable: boolean } | null };
let settings: Settings = { require_approval: false, has_password: true };
// Segura a resposta do DELETE até o teste soltar: abre a janela de trocar de conta no meio.
let deleteGate: Promise<void> | null = null;
// Relógio fixo: a linha calcula "pediu há" a partir dele; o pedido chegou dois minutos antes.
const CREATED_AT = 1_794_000_000;
const NOW = new Date((CREATED_AT + 120) * 1000);
const row = (device_id: string, name: string, status: string) => ({ device_id, name, status, created_at: CREATED_AT, approved_at: null, revoked_at: null });

const button = (label: string) => [...el.querySelectorAll('[role="button"]')].find((b) => b.getAttribute('aria-label') === label) as HTMLButtonElement | undefined;
const serviceCalls = () => vi.mocked(fetch).mock.calls.map(([input, init]) => ({ url: new URL(String(input)), method: init?.method ?? 'GET',
  device: new Headers(init?.headers).get('X-Hangar-Device') }));
const tickets = () => serviceCalls().filter((call) => /^\/v1\/machines\/\w+\/devices$/.test(call.url.pathname)).map((call) => call.url.pathname);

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
  removeStatus = 204;
  devicesFail = false;
  deletedWith = null;
  deleteSessionDead = false;
  googleTaken = '';
  ios.modules = {};
  settings = { require_approval: false, has_password: true };
  deleteGate = null;
  vi.stubGlobal('fetch', vi.fn(async (input: string, init?: RequestInit) => {
    const url = new URL(input);
    if (url.origin !== CONNECT_SERVICE_URL) return json({});
    if (url.pathname === '/v1/machines') {
      if (machinesFail) throw new TypeError('network');
      return json(machineList);
    }
    if (url.pathname === '/v1/devices') return devicesFail ? json({}, 503) : json(accountRows);
    if (url.pathname === '/v1/accounts/email' && init?.method === 'PUT') {
      emailState = { email: emailState?.email ?? null, pending: JSON.parse(String(init.body)).email };
      return new Response(null, { status: 202 });
    }
    if (url.pathname === '/v1/accounts/email') return emailState ? json(emailState) : json({}, 404);
    if (url.pathname === '/v1/accounts/email/confirm') {
      emailState = { email: emailState?.pending ?? null, pending: null };
      return new Response(null, { status: 204 });
    }
    if (url.pathname === '/v1/accounts/settings') {
      if (init?.method === 'PUT') settings = { ...settings, ...JSON.parse(String(init.body)) };
      return json(settings);
    }
    if (url.pathname === '/v1/accounts/google') {
      if (init?.method !== 'DELETE') return json({ url: 'https://accounts.google.com/o/oauth2/v2/auth?state=s' });
      settings = { ...settings, google: null };
      return json(settings);
    }
    if (url.pathname === '/v1/accounts/google/finish') {
      if (googleTaken) return json({ taken: googleTaken });
      settings = { ...settings, google: { email: 'ana.lima@example.com', removable: true } };
      return json(settings);
    }
    if (url.pathname === '/v1/accounts/apple' && init?.method === 'DELETE') {
      settings = { ...settings, apple: null };
      return json(settings);
    }
    if (['/v1/accounts/apple', '/v1/accounts/deletion-apple', '/v1/accounts/email-apple'].includes(url.pathname)) return json({ nonce: 'n1' });
    if (url.pathname === '/v1/accounts/apple/finish') {
      settings = { ...settings, apple: { email: 'ana@icloud.example', removable: true } };
      return json(settings);
    }
    if (url.pathname === '/v1/accounts/deletion-code') return json({ request_id: 'req1' });
    if (url.pathname === '/v1/devices/ad1') return json({ status: deviceStatus });
    const removing = /^\/v1\/machines\/([^/]+)$/.exec(url.pathname)?.[1];
    if (removing && init?.method === 'DELETE') {
      if (removeStatus !== 204) return json({ error: 'eco' }, removeStatus);
      machineList = machineList.filter((item) => item.machine_id !== removing);
      return new Response(null, { status: 204 });
    }
    if (url.pathname === '/v1/accounts' && init?.method === 'DELETE') {
      const { password, email_code, apple } = JSON.parse(String(init.body));
      if (deleteGate) await deleteGate;
      if (deleteSessionDead) return json({ error: 'não autorizado', reason: null }, 401);
      if (email_code) {
        if (email_code.request_id !== 'req1' || email_code.code !== '123456') return json({ error: 'código', reason: 'wrong_code' }, 401);
        deletedWith = 'code';
        return new Response(null, { status: 204 });
      }
      if (apple) {
        deletedWith = apple.identity_token;
        return new Response(null, { status: 204 });
      }
      if (password !== ACCOUNT_PASSWORD) return json({ error: 'senha incorreta', reason: 'wrong_password' }, 401);
      deletedWith = password;
      return new Response(null, { status: 204 });
    }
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

const render = () => act(async () => root.render(<ConnectMachines />));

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
  expect(el.textContent).toContain(m.connect_row_waiting());
  expect(tickets()).toEqual([]);
  expect(el.textContent).not.toContain(m.connect_devices_all());
});

describe('conta sem computador', () => {
  const press = async (label: string) => {
    const target = el.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
    expect(target, label).toBeTruthy();
    await act(async () => target!.click());
  };
  const shown = () => vi.waitFor(() => expect(el.textContent).toContain(m.connect_install_missing()));
  beforeEach(() => {
    machinesFail = false;
    for (const fn of [mocks.push, mocks.replace, mocks.share]) fn.mockClear();
    mocks.vault.set('cp_connect_install_id_v1', 'a'.repeat(32));
    for (const { id } of useServers.getState().servers) useServers.getState().remove(id);
  });

  it('com o computador já neste celular por outro caminho, fica a lista vazia', async () => {
    useServers.getState().add({ baseUrl: 'http://pc.test:8765', token: 't', label: 'pc' });
    await render();
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_machines_empty()));
    expect(el.textContent).not.toContain(m.connect_install_missing());
  });

  it('a leitura que falha mostra o erro sem tirar os passos', async () => {
    await render();
    await shown();
    machinesFail = true;
    await act(async () => { await useConnect.getState().refreshMachines(); });
    expect(button(m.mobile_machines_retry())).toBeTruthy();
    expect(el.textContent).toContain(m.connect_install_missing());
    expect(el.textContent).not.toContain(m.connect_release_waiting());
  });

  it('pendente mostra os passos e o código, não "Esperando liberação"', async () => {
    await render();
    await shown();
    await vi.waitFor(() => expect(el.textContent).toContain(installCode('a'.repeat(32))));
    // O e-mail, e não o nome da conta, que pode ser sorteado.
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_step_sign_in({ name: 'acme@example.com' })));
    expect(el.textContent).toContain(m.connect_waiting_computer());
    expect(el.textContent).not.toContain(m.connect_release_waiting());
    expect(el.textContent).not.toContain(m.connect_account_computers_title());

    await press(m.install_send());
    expect(mocks.share).toHaveBeenCalledOnce();
    await press(m.connect_step_command());
    await press(m.demo_question());
    expect(mocks.push.mock.calls).toEqual([['/install'], ['/help']]);
  });

  it.each([
    ['sem e-mail', null],
    ['com o e-mail escondido pela Apple', 'x1@privaterelay.appleid.com'],
  ])('conta sem senha %s cadastra um e-mail antes de entrar no computador, sem pedir senha', async (_case, email) => {
    deviceStatus = 'approved';
    emailState = { email, pending: null };
    settings = { require_approval: false, has_password: false, apple_available: true, apple: { email: 'ana@icloud.example', removable: false } };
    withAppleBinary();
    await onIphone(async () => {
      await render();
      await shown();
      await vi.waitFor(() => expect(el.textContent).toContain(m.connect_step_email()));
      expect(el.textContent).not.toContain(m.connect_email_banner());

      await vi.waitFor(() => expect(button(m.connect_email_add())).toBeTruthy());
      await press(m.connect_email_add());
      expect(el.querySelector(`input[aria-label="${m.connect_email_current_password()}"]`)).toBeNull();
      await type(m.connect_email(), 'ana@example.com');
      const send = [...el.querySelectorAll('[role="button"]')].filter((b) => ([m.connect_email_add(), m.connect_email_change()] as string[]).includes(b.getAttribute('aria-label') ?? '')).at(-1) as HTMLElement;
      await act(async () => send.click());
      await vi.waitFor(() => expect(el.textContent).toContain(m.connect_email_code_hint({ email: 'ana@example.com' })));
      await type(m.connect_email_code(), '123456');
      await press(m.comum_confirmar());
      await vi.waitFor(() => expect(el.textContent).toContain(m.connect_step_sign_in({ name: 'ana@example.com' })));
    });
    const sent = vi.mocked(fetch).mock.calls.find(([input, init]) => new URL(String(input)).pathname === '/v1/accounts/email' && init?.method === 'PUT');
    expect(JSON.parse(String(sent![1]!.body))).toEqual({ name: 'acme', email: 'ana@example.com', apple: { identity_token: 'id-token', authorization_code: 'auth-code' } });
  });

  it('liberada, não pede liberação nem mostra o código', async () => {
    deviceStatus = 'approved';
    await render();
    await shown();
    expect(el.textContent).not.toContain(m.connect_step_release_body());
    expect(el.textContent).not.toContain(installCode('a'.repeat(32)));
  });

  it('sem acesso, avisa e volta à entrada para provar de novo quem é', async () => {
    deviceStatus = 'revoked';
    await render();
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_device_revoked_notice()));
    expect(el.textContent).not.toContain(m.connect_install_missing());
    expect(el.textContent).toContain(m.connect_account_computers_title());
    await press(m.connect_reenter());
    await vi.waitFor(() => expect(useConnect.getState().account).toBeNull());
  });

  it('a demonstração só é oferecida a quem não tem servidor', async () => {
    await render();
    await shown();
    await press(m.connect_demo_meanwhile());
    expect(hasDemo(useServers.getState().servers)).toBe(true);
    expect(mocks.replace).toHaveBeenCalledWith('/');
    expect(el.querySelector(`[aria-label="${m.connect_demo_meanwhile()}"]`)).toBeNull();
  });

  it('o computador que entra na conta troca os passos pela lista, sem toque', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(NOW);
    await render();
    await shown();
    machineList = [pc3];
    await act(async () => { vi.advanceTimersByTime(10_000); });
    await vi.waitFor(() => expect(el.textContent).toContain('pc3'));
    expect(el.textContent).not.toContain(m.connect_install_missing());
    expect(el.textContent).toContain(m.connect_release_title());
  });
});

it('cada linha diz a situação do computador, e o que a pessoa tirou só volta pelo Adicionar', async () => {
  deviceStatus = 'approved';
  machinesFail = false;
  machineList = [{ ...pc3, machine_id: 'pc1', name: 'pc1', host: 'pc1.acme.hangar.dev.br' }, pc3,
    { machine_id: 'pc5', name: 'pc5', host: 'pc5.acme.hangar.dev.br', online: false }];
  useConnect.getState().removeFromApp(pc3);
  await render();
  const add = `${m.connect_row_add()}, pc3`;
  await vi.waitFor(() => expect(button(add)).toBeTruthy());
  expect(el.textContent).toContain(m.connect_row_in_app());
  expect(el.textContent).toContain(m.connect_row_when_on());
  expect(tickets()).toEqual([]);

  await act(async () => button(add)!.click());
  await vi.waitFor(() => expect(tickets()).toEqual(['/v1/machines/pc3/devices']));
});

it('"Tirar deste app" tira só daqui, e o computador não volta sozinho', async () => {
  deviceStatus = 'approved';
  machinesFail = false;
  machineList = [{ ...pc3, machine_id: 'pc1', name: 'pc1', host: 'pc1.acme.hangar.dev.br' }];
  await render();
  await vi.waitFor(() => expect(button('pc1')).toBeTruthy());
  await act(async () => button('pc1')!.click());
  await act(async () => button(m.connect_remove_from_app())!.click());
  expect(useServers.getState().servers.map((server) => server.id)).toEqual(['pc2']);
  await act(async () => { await useConnect.getState().refreshMachines(); });
  expect(button(`${m.connect_row_add()}, pc1`)).toBeTruthy();
  expect(tickets()).toEqual([]);
  expect(serviceCalls().some((call) => call.method === 'DELETE')).toBe(false);
});

it('"Exigir aprovação" mostra o ajuste da conta e o toque o liga no serviço', async () => {
  deviceStatus = 'approved';
  machinesFail = false;
  await render();
  const toggle = () => el.querySelector(`[role="switch"][aria-label="${m.connect_require_approval_title()}"]`) as HTMLElement | null;
  await vi.waitFor(() => expect(toggle()).toBeTruthy());
  expect(toggle()!.getAttribute('aria-checked')).toBe('false');
  await act(async () => toggle()!.click());
  await vi.waitFor(() => expect(toggle()!.getAttribute('aria-checked')).toBe('true'));
  expect(settings.require_approval).toBe(true);
});

describe('vincular o Google', () => {
  const link = () => button(`${m.connect_google_link()}, ${m.connect_google()}`);
  const unlink = () => button(`${m.connect_google_unlink()}, ${m.connect_google()}`);
  beforeEach(() => {
    deviceStatus = 'approved';
    machinesFail = false;
    settings = { ...settings, google_available: true, google: null };
  });

  it('Vincular espera o navegador, o retorno mostra o e-mail, e Desvincular desfaz sem perguntar', async () => {
    const { Alert } = await import('react-native');
    const alert = vi.spyOn(Alert, 'alert');
    await render();
    await vi.waitFor(() => expect(link()).toBeTruthy());
    expect(el.textContent).toContain(m.connect_google_hint_short());

    await act(async () => link()!.click());
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_google_linking()));
    expect(link()).toBeUndefined();
    await vi.waitFor(() => expect(mocks.vault.has('cp_connect_google_v1')).toBe(true));

    await act(async () => { await useConnect.getState().finishGoogle({ code: 'fixture-code' }); });
    expect(el.textContent).toContain('ana.lima@example.com');
    expect(el.textContent).not.toContain(m.connect_google_linking());

    await act(async () => unlink()!.click());
    await vi.waitFor(() => expect(link()).toBeTruthy());
    expect(el.textContent).not.toContain('ana.lima@example.com');
    expect(alert).not.toHaveBeenCalled();
    alert.mockRestore();
  });

  it('voltar ao app sem retorno encerra o "Vinculando…"', async () => {
    const { AppState } = await import('react-native');
    let change: (state: string) => void = () => {};
    const listen = vi.spyOn(AppState, 'addEventListener').mockImplementation(((_event: string, listener: typeof change) => {
      change = listener;
      return { remove: () => {} };
    }) as never);
    await render();
    await vi.waitFor(() => expect(link()).toBeTruthy());
    await act(async () => link()!.click());
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_google_linking()));
    await act(async () => change('active'));
    expect(link()).toBeTruthy();
    listen.mockRestore();
  });

  it('Google de outra conta com computadores avisa e continua oferecendo Vincular', async () => {
    googleTaken = 'ana.antiga@example.com';
    await render();
    await vi.waitFor(() => expect(link()).toBeTruthy());
    await act(async () => link()!.click());
    await vi.waitFor(() => expect(mocks.vault.has('cp_connect_google_v1')).toBe(true));
    await act(async () => { await useConnect.getState().finishGoogle({ code: 'fixture-code' }); });
    expect(el.textContent).toContain(m.connect_google_taken({ email: 'ana.antiga@example.com' }));
    expect(link()).toBeTruthy();
  });

  it('Google que é a única entrada da conta mostra só o e-mail', async () => {
    settings = { ...settings, google: { email: 'ana.lima@example.com', removable: false } };
    await render();
    await vi.waitFor(() => expect(el.textContent).toContain('ana.lima@example.com'));
    expect(unlink()).toBeUndefined();
    expect(link()).toBeUndefined();
  });

  const settled = () => vi.waitFor(() => expect(useConnect.getState().settings).not.toBeNull());

  it('serviço antigo não mostra a linha', async () => {
    settings = { require_approval: false, has_password: true };
    await render();
    await settled();
    expect(el.textContent).not.toContain(m.connect_google());
  });

  it('no iPhone sem a Apple no binário a linha não aparece', async () => {
    await onIphone(async () => {
      await render();
      await settled();
      await act(async () => { expect(await loadAppleLogin()).toBeNull(); });
      expect(el.textContent).not.toContain(m.connect_google());
    });
  });
});

async function onIphone(work: () => Promise<void>) {
  const Platform = (await import('react-native')).Platform as { OS: string };
  const os = Platform.OS;
  Platform.OS = 'ios';
  try { await work(); } finally { Platform.OS = os; }
}
/** A tela já perguntou antes: quando esta resposta chega, a dela também chegou. */
const appleReady = () => act(async () => { expect(await loadAppleLogin()).toBeTruthy(); });
const withAppleBinary = () => {
  ios.modules = { ExponentConstants: { manifest: { ios: { usesAppleSignIn: true } } }, ExpoAppleAuthentication: {}, ExpoWebBrowser: {} };
};

describe('vincular a Apple', () => {
  const link = () => button(`${m.connect_google_link()}, ${m.connect_apple()}`);
  const unlink = () => button(`${m.connect_google_unlink()}, ${m.connect_apple()}`);
  beforeEach(() => {
    deviceStatus = 'approved';
    machinesFail = false;
    settings = { ...settings, google_available: true, google: null, apple_available: true, apple: null };
  });

  it('no iPhone vincula e desvincula, com o Google ao lado', async () => {
    withAppleBinary();
    await onIphone(async () => {
      await render();
      await appleReady();
      const probe = (globalThis as { appleProbe?: unknown[] }).appleProbe!;
      await vi.waitFor(() => expect(link()).toBeTruthy()).catch(async () => {
        const before = JSON.stringify(probe.slice(-40));
        const { settings: loaded, device } = useConnect.getState();
        await act(async () => { useConnect.setState({ emailError: 'fixture' }); });
        throw new Error(JSON.stringify({ before, after: probe.slice(-6), linkAfterStore: !!link(), loaded, device, text: el.textContent }));
      });
      expect(button(`${m.connect_google_link()}, ${m.connect_google()}`)).toBeTruthy();
      await act(async () => link()!.click());
      await vi.waitFor(() => expect(unlink()).toBeTruthy());
      expect(el.textContent).toContain('ana@icloud.example');
      await act(async () => unlink()!.click());
      await vi.waitFor(() => expect(link()).toBeTruthy());
    });
  });

  it('em outro aparelho a linha só aparece vinculada, e some ao desvincular', async () => {
    settings = { ...settings, apple: { email: 'ana@icloud.example', removable: true } };
    await render();
    await vi.waitFor(() => expect(unlink()).toBeTruthy());
    await act(async () => unlink()!.click());
    await vi.waitFor(() => expect(el.textContent).not.toContain('ana@icloud.example'));
    expect(link()).toBeUndefined();
  });
});

it('o pedido esperando aparece no topo, com o mesmo código do celular que pediu, e sai da lista de celulares', async () => {
  deviceStatus = 'approved';
  machinesFail = false;
  machineList = [pc3];
  const code = installCode('b'.repeat(32));
  accountRows = [row('ad1', 'iPhone', 'approved'), { ...row('ad2', 'Pixel', 'pending'), install_code: code }];
  await render();
  await vi.waitFor(() => expect(button(m.connect_request_release_label({ name: 'Pixel' }))).toBeTruthy());
  const text = el.textContent ?? '';
  expect(text).toContain(m.connect_request_help());
  expect(text).toContain(m.connect_request_code({ code }));
  expect(text).toContain(m.connect_ago_min({ n: 2 }));
  // Pedidos, depois computadores, depois celulares.
  const request = text.indexOf(m.connect_requests_title());
  expect(request).toBeGreaterThanOrEqual(0);
  expect(request).toBeLessThan(text.indexOf(m.connect_request_title({ name: 'Pixel' })));
  expect(request).toBeLessThan(text.indexOf(m.connect_devices_all()));
  expect(text.indexOf(m.connect_account_computers_title())).toBeLessThan(text.indexOf(m.connect_devices_all()));
  // O pendente não se repete como linha da lista de celulares.
  expect(button('Pixel')).toBeUndefined();
});

it('Liberar no pedido confirma e libera com a credencial deste aparelho; os liberados ficam em Celulares com acesso', async () => {
  deviceStatus = 'approved';
  accountRows = [row('ad1', 'iPhone', 'approved'), row('ad2', 'Pixel', 'pending'), { ...row('ad3', 'Moto', 'approved'), approved_at: CREATED_AT },
    row('ad4', 'fixture-gone', 'revoked')];
  let release: (() => void) | undefined;
  const { Alert } = await import('react-native');
  const alert = vi.spyOn(Alert, 'alert').mockImplementation((_t, _b, buttons) => {
    release = (buttons as { text: string; onPress?: () => void }[] | undefined)?.find((b) => b.text === m.connect_account_device_release())?.onPress;
  });
  await render();
  await vi.waitFor(() => expect(button(m.connect_request_release_label({ name: 'Pixel' }))).toBeTruthy());
  expect(button('Moto')).toBeTruthy();
  expect(el.textContent).toContain(m.connect_released_today());
  expect(el.textContent).toContain('fixture-phone');
  expect(el.textContent).not.toContain('fixture-gone');

  await act(async () => button(m.connect_request_release_label({ name: 'Pixel' }))!.click());
  expect(alert.mock.calls.at(-1)![0]).toBe(m.connect_account_device_release_title({ name: 'Pixel' }));
  await act(async () => release!());

  await vi.waitFor(() => expect(serviceCalls().filter((call) => call.url.pathname === '/v1/devices/ad2/approve')
    .map((call) => `${call.method} ${call.device}`)).toEqual(['POST ad1']));
  alert.mockRestore();
});

it('computador da conta sai de Celulares; o pedido de um computador fica em Pedidos de acesso', async () => {
  deviceStatus = 'approved';
  accountRows = [row('ad1', 'iPhone', 'approved'), { ...row('ad3', 'Moto', 'approved'), approved_at: CREATED_AT },
    { ...row('m1', 'notebook', 'approved'), kind: 'machine' }, { ...row('m2', 'casa', 'pending'), kind: 'machine' }];
  await render();
  await vi.waitFor(() => expect(button('Moto')).toBeTruthy());
  expect(button('notebook')).toBeUndefined();
  expect(el.textContent).not.toContain('notebook');
  expect(button(m.connect_request_release_label({ name: 'casa' }))).toBeTruthy();
  // Este aparelho e o Moto: o computador não conta.
  expect(el.textContent).toContain(`${m.connect_devices_all()}  2`);
  expect(el.textContent).toContain(`${m.connect_requests_title()}  1`);
  // A dica do tour aponta a lista de celulares.
  expect(useAnchors.getState().onScreen).toContain('connect-phones');
});

it('aparelhos de teste viram uma linha só, e Tirar os N tira o acesso de cada um', async () => {
  deviceStatus = 'approved';
  const test = (id: string, name: string, used: number) => ({ ...row(id, name, 'approved'), approved_at: CREATED_AT, test: true, last_used: used, city: 'Uberlândia, MG' });
  accountRows = [row('ad1', 'iPhone', 'approved'), test('t1', 'Emulador A', CREATED_AT - 600), test('t2', 'Emulador B', CREATED_AT - 60), test('t3', 'Emulador C', CREATED_AT - 3600)];
  let confirmRevoke: (() => void) | undefined;
  const { Alert } = await import('react-native');
  const alert = vi.spyOn(Alert, 'alert').mockImplementation((_t, _b, buttons) => {
    confirmRevoke = (buttons as { text: string; onPress?: () => void }[] | undefined)?.find((b) => b.text === m.connect_phones_test_revoke({ n: 3 }))?.onPress;
  });
  await render();
  const label = `Emulador B, ${m.connect_phones_test({ n: 3 })}`;
  await vi.waitFor(() => expect(button(label)).toBeTruthy());
  for (const name of ['Emulador A', 'Emulador C']) expect(el.textContent).not.toContain(name);
  const text = el.textContent ?? '';
  expect(text).toContain(m.connect_phones_test_revoke({ n: 3 }));
  // Cidade e uso do mais recente (o B), liberados hoje.
  expect(text).toContain('Uberlândia, MG');
  expect(text).toContain(m.connect_used({ when: m.connect_ago_min({ n: 3 }) }));
  expect(text).toContain(m.connect_released_many_today());

  await act(async () => button(label)!.click());
  expect(alert.mock.calls.at(-1)![0]).toBe(m.connect_phones_test_revoke_title({ n: 3 }));
  await act(async () => confirmRevoke!());
  await vi.waitFor(() => expect(serviceCalls().filter((call) => call.method === 'DELETE').map((call) => `${call.url.pathname} ${call.device}`).sort())
    .toEqual(['/v1/devices/t1 ad1', '/v1/devices/t2 ad1', '/v1/devices/t3 ad1']));
  alert.mockRestore();
});

it('computador mostra no ar ou desligado com a cidade, quando foi visto e se já está no app', async () => {
  deviceStatus = 'approved';
  machinesFail = false;
  const pc1: ConnectMachine = { machine_id: 'pc1', name: 'pc1', host: 'pc1.acme.hangar.dev.br', online: true, city: 'Uberlândia, MG' };
  const mac: ConnectMachine = { machine_id: 'mac', name: 'mac', host: 'mac.acme.hangar.dev.br', online: false, city: 'São Paulo, SP',
    last_seen: CREATED_AT - 6 * 86_400 };
  machineList = [pc1, mac];
  await render();
  await vi.waitFor(() => expect(button('pc1')).toBeTruthy());
  const text = el.textContent ?? '';
  expect(text).toContain(m.connect_computer_online());
  expect(text).toContain(m.connect_row_in_app());
  expect(text).toContain(m.connect_seen_in({ when: m.connect_ago_days({ n: 6 }) }));
  expect(text).toContain('São Paulo, SP');
});

async function type(label: string, value: string) {
  const input = el.querySelector(`input[aria-label="${label}"]`) as HTMLInputElement;
  expect(input, label).toBeTruthy();
  await act(async () => setFieldValue(input, value));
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
  const adds = () => [...el.querySelectorAll('[role="button"]')].filter((b) => b.getAttribute('aria-label') === m.connect_email_add());
  expect(adds(), 'o aviso traz o botão; a linha da conta não o repete').toHaveLength(1);
  // Sem e-mail é quem a dica procura: ela aponta o botão do aviso.
  expect(useAnchors.getState().onScreen).toContain('connect-email');

  await act(async () => button(m.connect_email_later())!.click());
  expect(el.textContent).not.toContain(m.connect_email_banner());
  expect(adds(), 'sem o aviso, a linha da conta volta a cadastrar').toHaveLength(1);
  expect(useAnchors.getState().onScreen).toContain('connect-email');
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
  // A dica do tour aponta a linha de trocar o e-mail.
  expect(useAnchors.getState().onScreen).toContain('connect-email');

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
  expect(useAnchors.getState().onScreen).not.toContain('connect-email');
  expect(el.textContent).not.toContain(m.connect_email_banner());
  expect(el.textContent).not.toContain(m.connect_email());
  expect(el.textContent).not.toContain(m.mobile_machines_invalid_response());
});

it('Recusar no pedido recusa direto, com a credencial deste aparelho', async () => {
  deviceStatus = 'approved';
  accountRows = [row('ad1', 'iPhone', 'approved'), row('ad2', 'Pixel', 'pending')];
  await render();
  await vi.waitFor(() => expect(button(m.connect_request_deny_label({ name: 'Pixel' }))).toBeTruthy());
  await act(async () => button(m.connect_request_deny_label({ name: 'Pixel' }))!.click());
  await vi.waitFor(() => expect(serviceCalls().filter((call) => call.url.pathname === '/v1/devices/ad2')
    .map((call) => `${call.method} ${call.device}`)).toEqual(['DELETE ad1']));
});

it('sem celular liberado, a lista de celulares diz que está vazia', async () => {
  deviceStatus = 'approved';
  machinesFail = false;
  accountRows = [row('ad2', 'Pixel', 'revoked')];
  await render();
  await vi.waitFor(() => expect(el.textContent).toContain(m.connect_phones_empty()));
});

it('lista de celulares que falha mostra o erro e Tentar de novo, que relê', async () => {
  deviceStatus = 'approved';
  machinesFail = false;
  devicesFail = true;
  await render();
  await vi.waitFor(() => expect(el.textContent).toContain(m.connect_error_unavailable()));
  expect(el.textContent).not.toContain(m.connect_phones_empty());
  devicesFail = false;
  accountRows = [row('ad3', 'Moto', 'approved')];
  await act(async () => button(m.mobile_machines_retry())!.click());
  await vi.waitFor(() => expect(button('Moto')).toBeTruthy());
  expect(button(m.mobile_machines_retry())).toBeUndefined();
});

describe('remover um computador da conta', () => {
  const pc1: ConnectMachine = { machine_id: 'pc1', name: 'pc1', host: 'pc1.acme.hangar.dev.br', online: true };
  let confirmRemove: (() => void) | undefined;
  let alertTitle = '';
  let alert: { mockRestore(): void } | undefined;
  beforeEach(async () => {
    deviceStatus = 'approved';
    machinesFail = false;
    machineList = [pc1, pc3];
    const { Alert } = await import('react-native');
    alert = vi.spyOn(Alert, 'alert').mockImplementation((title, _b, buttons) => {
      alertTitle = title;
      confirmRemove = (buttons as { text: string; onPress?: () => void }[] | undefined)?.find((b) => b.text === m.connect_computer_remove())?.onPress;
    });
  });
  afterEach(() => { alert?.mockRestore(); });

  async function openAndConfirm(name: string) {
    await vi.waitFor(() => expect(button(name)).toBeTruthy());
    await act(async () => button(name)!.click());
    const remove = button(m.connect_computer_remove());
    expect(remove, 'o detalhe traz Remover da conta').toBeTruthy();
    await act(async () => remove!.click());
    expect(alertTitle).toBe(m.connect_computer_remove_title({ name }));
    await act(async () => confirmRemove!());
  }

  it('o toque abre o detalhe; confirmado, apaga na conta, tira o servidor deste app e relê a lista', async () => {
    await render();
    await openAndConfirm('pc1');
    await vi.waitFor(() => expect(serviceCalls().filter((call) => call.method === 'DELETE' && call.url.pathname === '/v1/machines/pc1')
      .map((call) => call.device)).toEqual(['ad1']));
    await vi.waitFor(() => expect(useServers.getState().servers.map((server) => server.id)).toEqual(['pc2']));
    const removedAt = serviceCalls().findIndex((call) => call.method === 'DELETE' && call.url.pathname === '/v1/machines/pc1');
    expect(serviceCalls().slice(removedAt).some((call) => call.method === 'GET' && call.url.pathname === '/v1/machines')).toBe(true);
    // Relida sem ele, a linha e o detalhe somem.
    await vi.waitFor(() => expect(button('pc1')).toBeUndefined());
    expect(button(m.connect_computer_remove())).toBeUndefined();
  });

  it('recusa do serviço aparece no detalhe e o servidor fica', async () => {
    removeStatus = 503;
    await render();
    await openAndConfirm('pc1');
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_error_unavailable()));
    expect(useServers.getState().servers.map((server) => server.id)).toEqual(['pc1', 'pc2']);
    expect(button(m.connect_computer_remove())).toBeTruthy();
  });
});

it('com um e-mail ainda pendente não mostra o aviso: a linha da conta já diz que falta confirmar', async () => {
  emailState = { email: null, pending: 'ana@example.com' };
  await render();
  await vi.waitFor(() => expect(el.textContent).toContain(m.connect_email_pending({ email: 'ana@example.com' })));
  expect(el.textContent).not.toContain(m.connect_email_banner());
});

describe('excluir conta', () => {
  const open = async () => {
    mocks.vault.set('cp_connect_account_v1', JSON.stringify({ name: 'acme', token: 'account-token', serviceUrl: CONNECT_SERVICE_URL }));
    machinesFail = false;
    await render();
    await act(async () => button(m.connect_delete_account())!.click());
  };
  const confirmButton = () => button(m.connect_delete_account_confirm());

  it('fecha a folha antes de sair da conta: a folha nativa desmontada aberta fica presa na tela', async () => {
    mocks.sheetEvents.length = 0;
    await open();
    const stop = useConnect.subscribe((s) => { if (!s.account && !mocks.sheetEvents.includes('account-gone')) mocks.sheetEvents.push('account-gone'); });
    await type(m.connect_delete_account_password(), ACCOUNT_PASSWORD);
    await act(async () => confirmButton()!.click());
    await vi.waitFor(() => expect(useConnect.getState().account).toBeNull());
    stop();
    expect(mocks.sheetEvents).toEqual(['sheet-dismissed', 'account-gone']);
  });

  it('o X só pede para fechar: quem conclui é o fechamento nativo da folha', async () => {
    mocks.sheetEvents.length = 0;
    await open();
    await act(async () => button(m.sessao_fechar())!.click());
    expect(mocks.sheetEvents).toEqual(['sheet-dismissed']);
    expect(button(m.connect_delete_account_confirm())).toBeFalsy();
  });

  it('folha fechada pelo X durante o pedido não segura a saída da conta', async () => {
    await open();
    let answer: (r: Response) => void = () => {};
    const original = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation((input, init) => (new URL(String(input)).pathname === '/v1/accounts' && init?.method === 'DELETE'
      ? new Promise<Response>((resolve) => { answer = resolve; }) : original(input, init)));
    await type(m.connect_delete_account_password(), ACCOUNT_PASSWORD);
    await act(async () => confirmButton()!.click());
    await act(async () => button(m.sessao_fechar())!.click());
    await act(async () => answer(new Response(null, { status: 204 })));
    await vi.waitFor(() => expect(useConnect.getState().account).toBeNull(), { timeout: 1000 });
  });

  it('pede a senha, exclui a conta no serviço e sai dela com o aviso', async () => {
    const success = vi.spyOn(haptic, 'success');
    await open();
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_delete_account_body({ name: 'acme@example.com' })));
    const before = confirmButton()!;
    expect(before.disabled || before.getAttribute('aria-disabled') === 'true').toBe(true);
    await type(m.connect_delete_account_password(), ACCOUNT_PASSWORD);
    await act(async () => confirmButton()!.click());
    await vi.waitFor(() => expect(useConnect.getState().account).toBeNull());
    expect(deletedWith).toBe(ACCOUNT_PASSWORD);
    expect(useConnect.getState().notice).toBe(m.connect_account_deleted());
    expect(mocks.vault.has('cp_connect_account_v1')).toBe(false);
    expect(success).toHaveBeenCalled();
    success.mockRestore();
  });

  it('conta sem senha: não oferece trocar senha nem e-mail, e é excluída pelo código do e-mail', async () => {
    deviceStatus = 'approved';
    settings = { require_approval: false, has_password: false };
    mocks.vault.set('cp_connect_account_v1', JSON.stringify({ name: 'acme', token: 'account-token', serviceUrl: CONNECT_SERVICE_URL }));
    machinesFail = false;
    await render();
    await vi.waitFor(() => expect(button(m.connect_password_title())).toBeUndefined());
    expect(button(m.connect_email_change())).toBeUndefined();
    await act(async () => button(m.connect_delete_account())!.click());
    expect(el.querySelector(`input[aria-label="${m.connect_delete_account_password()}"]`)).toBeNull();

    await act(async () => button(m.connect_reset_send())!.click());
    await vi.waitFor(() => expect(confirmButton()).toBeTruthy());
    await type(m.connect_email_code(), '000000');
    await act(async () => confirmButton()!.click());
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_email_code_wrong()));
    expect(useConnect.getState().account).not.toBeNull();
    await type(m.connect_email_code(), '123456');
    await act(async () => confirmButton()!.click());
    await vi.waitFor(() => expect(useConnect.getState().account).toBeNull());
    expect(deletedWith).toBe('code');
  });

  it('sem senha, e-mail nem a Apple neste aparelho, diz o que falta em vez de mandar código', async () => {
    deviceStatus = 'approved';
    emailState = { email: null, pending: null };
    settings = { require_approval: false, has_password: false, apple_available: true, apple: { email: 'ana@icloud.example', removable: false } };
    await open();
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_delete_account_on_iphone()));
    expect(button(m.connect_reset_send())).toBeUndefined();
    expect(confirmButton()).toBeUndefined();
  });

  it.each([
    ['sem e-mail', null],
    ['com o e-mail escondido', 'x1@privaterelay.appleid.com'],
  ])('conta %s que entra pela Apple é excluída com ela, sem pedir senha nem código', async (_case, email) => {
    withAppleBinary();
    deviceStatus = 'approved';
    emailState = { email, pending: null };
    settings = { require_approval: false, has_password: false, apple_available: true, apple: { email: 'ana@icloud.example', removable: false } };
    await onIphone(async () => {
      await open();
      await appleReady();
      await vi.waitFor(() => expect(button(m.connect_delete_account_apple())).toBeTruthy());
      expect(el.querySelector(`input[aria-label="${m.connect_delete_account_password()}"]`)).toBeNull();
      expect(button(m.connect_reset_send())).toBeUndefined();
      await act(async () => button(m.connect_delete_account_apple())!.click());
      await vi.waitFor(() => expect(useConnect.getState().account).toBeNull());
    });
    expect(deletedWith).toBe('id-token');
  });

  it('senha errada mantém a conta e a folha aberta com o erro', async () => {
    await open();
    await type(m.connect_delete_account_password(), 'senha-errada');
    await act(async () => confirmButton()!.click());
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_error_wrong_password()));
    expect(useConnect.getState().account?.name).toBe('acme');
    expect(deletedWith).toBeNull();
    expect(confirmButton()).toBeTruthy();
  });

  it('sessão já vencida no serviço sai da conta com o aviso de sessão encerrada, sem dizer senha errada', async () => {
    const success = vi.spyOn(haptic, 'success');
    await open();
    deleteSessionDead = true;
    await type(m.connect_delete_account_password(), ACCOUNT_PASSWORD);
    await act(async () => confirmButton()!.click());
    await vi.waitFor(() => expect(useConnect.getState().account).toBeNull());
    expect(useConnect.getState().notice).toBe(m.connect_session_ended());
    expect(deletedWith).toBeNull();
    expect(success).not.toHaveBeenCalled();
    success.mockRestore();
  });

  it.each([['excluída', false], ['com a sessão vencida', true]])('conta trocada enquanto a exclusão de outra corria fica aberta (%s)', async (_, dead) => {
    await open();
    deleteSessionDead = dead;
    let release = () => {};
    deleteGate = new Promise<void>((resolve) => { release = resolve; });
    await type(m.connect_delete_account_password(), ACCOUNT_PASSWORD);
    await act(async () => confirmButton()!.click());
    await vi.waitFor(() => expect(serviceCalls().some((call) => call.method === 'DELETE' && call.url.pathname === '/v1/accounts')).toBe(true));
    const other = { name: 'beta', token: 'beta-token', serviceUrl: CONNECT_SERVICE_URL };
    mocks.vault.set('cp_connect_account_v1', JSON.stringify(other));
    useConnect.setState({ account: other });
    release();
    await vi.waitFor(() => expect(useConnect.getState().account).toEqual(other));
    await act(async () => { await Promise.resolve(); });
    expect(useConnect.getState().account).toEqual(other);
    expect(mocks.vault.get('cp_connect_account_v1')).toBe(JSON.stringify(other));
  });
});
