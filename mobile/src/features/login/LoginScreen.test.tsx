// @vitest-environment happy-dom
import React, { act, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, type Server } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ vault: new Map<string, string>(), replace: vi.fn(), push: vi.fn() }));
vi.mock('expo-secure-store', () => ({
  getItemAsync: async (key: string) => mocks.vault.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => { mocks.vault.set(key, value); },
  deleteItemAsync: async (key: string) => { mocks.vault.delete(key); },
}));
vi.mock('expo-constants', () => ({ default: { deviceName: 'fixture-phone' } }));
// A fronteira nativa do iPhone: os módulos do binário e a folha da Apple.
const ios = vi.hoisted(() => ({ modules: {} as Record<string, unknown>, available: true, signIn: vi.fn() }));
vi.mock('expo', () => ({ requireOptionalNativeModule: (name: string) => ios.modules[name] ?? null }));
vi.mock('expo-apple-authentication', () => ({
  isAvailableAsync: async () => ios.available, signInAsync: ios.signIn, AppleAuthenticationScope: { FULL_NAME: 0, EMAIL: 1 },
  AppleAuthenticationButtonType: { SIGN_IN: 0 }, AppleAuthenticationButtonStyle: { WHITE: 0, WHITE_OUTLINE: 1, BLACK: 2 },
  AppleAuthenticationButton: ({ onPress }: { onPress: () => void }) => <button aria-label="fixture-apple" onClick={onPress} />,
}));
vi.mock('expo-router', () => ({ useFocusEffect: () => {}, useRouter: () => ({ push: mocks.push, replace: mocks.replace }) }));
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(),
  TextInput: (p: { accessibilityLabel?: string; value?: string; editable?: boolean; onChangeText?: (t: string) => void }) =>
    <input aria-label={p.accessibilityLabel} disabled={p.editable === false} value={p.value ?? ''} onChange={(e) => p.onChangeText?.(e.target.value)} />,
}));
vi.mock('react-native-keyboard-controller', () => ({
  KeyboardAwareScrollView: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  KeyboardAvoidingView: ({ children }: { children: ReactNode }) => <div>{children}</div>,
}));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ open, children }: { open: boolean; children: ReactNode }) => (open ? <div>{children}</div> : null) }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => <div>{children}</div> }));
vi.mock('../../ui/Toast', () => ({ toast: { ok: vi.fn(), erro: vi.fn() } }));
vi.mock('../connect/ConnectHero', () => ({ ConnectMark: () => null }));
vi.mock('./QrScanner', () => ({ QrScanner: () => <div>fixture-qr-scanner</div> }));
vi.mock('../share/InvitePanel', () => ({ InvitePanel: () => <div>fixture-invite-panel</div> }));
vi.mock('expo-blur', () => ({ BlurView: ({ children }: { children: ReactNode }) => children }));
vi.mock('expo-glass-effect', () => ({ GlassView: ({ children }: { children: ReactNode }) => children, isLiquidGlassAvailable: () => false }));
vi.mock('expo-clipboard', () => ({ setStringAsync: vi.fn() }));
// O pacote de verdade carrega o react-native real (Flow), que o Node não lê.
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({ getString: () => undefined, getNumber: () => undefined, getBoolean: () => undefined, set: () => {}, remove: () => {} }) }));
// A conta de verdade leva 600 mil voltas de PBKDF2; aqui a senha certa só precisa dar o hash certo.
vi.mock('./syncCrypto', () => ({
  syncCrypto: {
    deriveKeys: async (password: string) => ({ authHash: password === 'fixture-right' ? 'fixture-auth' : 'fixture-wrong', encKey: new Uint8Array(32) }),
    decryptJson: () => [{ id: 'g1', label: 'notebook', baseUrl: 'https://notebook.acme.hangar.dev.br', token: 'guest-token' }],
  },
}));

import { useServers } from '../../stores/servers';
import { loadAppleLogin } from '../connect/appleLogin';
import { CONNECT_SERVICE_URL, useConnect } from '../connect/connectStore';
import { LoginScreen } from './LoginScreen';
import { hasDemo } from '../../net/demo';
import * as m from '@hangar/core/src/paraglide/messages';
import { setFieldValue } from '../../tests/dom';

const GUEST_HOST = 'https://notebook.acme.hangar.dev.br';
const MACHINE_HOST = 'https://pc2.acme.hangar.dev.br';
const ACCOUNT_KEY = 'cp_connect_account_v1';
// Desligada: aparece sem marcar, e nenhum pedido de entrada sai dela.
const OFF_MACHINE = { machine_id: 'pc1', name: 'fixture-pc', host: 'pc1.acme.hangar.dev.br', online: false };
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
let root: Root;
let el: HTMLDivElement;
let lookup: () => Response | Promise<Response>;
let deviceStatus = 'pending';
let codeSupported = true;
let machineList: unknown[] = [OFF_MACHINE];

const button = (label: string) => [...el.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === label) as HTMLButtonElement | undefined;
const click = async (label: string) => {
  const target = button(label);
  expect(target, label).toBeTruthy();
  await act(async () => target!.click());
};
async function type(label: string, value: string) {
  const input = el.querySelector(`input[aria-label="${label}"]`) as HTMLInputElement;
  expect(input, label).toBeTruthy();
  await act(async () => setFieldValue(input, value));
}
const openPassword = async () => {
  await click(m.login_other_ways());
  await click(m.login_with_password());
};
const signIn = async (name: string, password: string) => {
  await openPassword();
  await type(m.login_account_or_user(), name);
  await type(m.login_senha(), password);
  await click(m.login_entrar());
};

async function setup(servers: Server[] = []) {
  mocks.vault.clear();
  mocks.vault.set('cp_servers_v1', JSON.stringify({ servers, activeId: servers[0]?.id ?? null }));
  await useServers.getState().load();
}

beforeEach(async () => {
  mocks.replace.mockReset();
  mocks.push.mockReset();
  await setup();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized: vi.fn(), origin: null, createEventSource: () => { throw new Error('sem SSE'); } });
  useConnect.setState(useConnect.getInitialState());
  deviceStatus = 'pending';
  codeSupported = true;
  machineList = [OFF_MACHINE];
  lookup = () => json({ kind: 'account' });
  vi.stubGlobal('fetch', vi.fn(async (input: string, init?: RequestInit) => {
    const url = new URL(input);
    if (url.origin === CONNECT_SERVICE_URL) {
      if (url.pathname === '/v1/lookup') return lookup();
      if (url.pathname === '/v1/sessions') {
        return JSON.parse(String(init?.body)).password === 'fixture-right' ? json({ token: 'account-token' }) : json({}, 401);
      }
      if (url.pathname === '/v1/login/email') return codeSupported ? json({ request_id: 'req1' }, 202) : json({}, 404);
      if (url.pathname === '/v1/login/email/confirm') {
        return JSON.parse(String(init?.body)).code === '123456' ? json({ token: 'code-token', name: 'k3x9', created: true }) : json({}, 401);
      }
      if (url.pathname === '/v1/login/apple') return json({ nonce: 'n1' });
      if (url.pathname === '/v1/login/apple/finish') return json({ error: 'x', reason: 'apple_email_has_account' }, 409);
      if (url.pathname === '/v1/accounts/password-reset/confirm') return json({ token: 'reset-token', name: 'acme' });
      if (url.pathname === '/v1/accounts/email') return json({ email: 'ana@example.com', pending: null });
      if (url.pathname === '/v1/devices' && init?.method === 'POST') return json({ device_id: 'ad1', device_secret: 'ad-secret' });
      if (url.pathname === '/v1/devices/ad1') return json({ status: deviceStatus });
      if (url.pathname === '/v1/devices') return json([]);
      if (url.pathname === '/v1/machines') return json(machineList);
      if (/^\/v1\/machines\/\w+\/devices$/.test(url.pathname)) return json({ url: MACHINE_HOST, ticket: '{"nonce":"n"}', signature: 'c2ln' });
      return json({});
    }
    // Bilhete pré-aprovado pela conta: a primeira consulta já entrega o token.
    if (url.origin === MACHINE_HOST) {
      if (url.pathname === '/api/connect/redeem') return json({ device_id: 'dev1', status: 'pending' }, 202);
      if (url.pathname === '/api/connect/redeem/status') return json({ status: 'approved', token: 'machine-token' });
      return json({});
    }
    if (url.origin === GUEST_HOST) {
      if (url.pathname === '/api/sync/prelogin') return json({ salt: 'AAAAAAAAAAAAAAAAAAAAAA==', iterations: 600_000 });
      if (url.pathname === '/api/sync/login') return JSON.parse(String(init?.body)).auth_hash === 'fixture-auth' ? json({ ok: true }) : json({}, 401);
      if (url.pathname === '/api/sync/vault') return json({ enc_blob: { iv: 'fixture-iv', data: 'fixture-data' }, rev: 1 });
      return json({ ok: true });
    }
    return json({});
  }));
  el = document.createElement('div');
  document.body.appendChild(el);
  root = createRoot(el);
});
afterEach(async () => {
  // A leitura do aparelho em voo é do store, que sobrevive ao teste.
  await act(async () => { await useConnect.getState().refreshDevices(); });
  await act(async () => root.unmount());
  el.remove();
  vi.unstubAllGlobals();
});

const render = () => act(async () => root.render(<LoginScreen />));

describe('Apple e Google na entrada', () => {
  let platform: { OS: string };
  let os = '';
  const full = { ExponentConstants: { manifest: { ios: { usesAppleSignIn: true } } }, ExpoAppleAuthentication: {}, ExpoWebBrowser: {} };
  const labels = () => [...el.querySelectorAll('button')].map((b) => b.getAttribute('aria-label'));
  // A tela já perguntou antes: quando esta resposta chega, a dela também chegou.
  const withoutApple = () => act(async () => { expect(await loadAppleLogin()).toBeNull(); });
  beforeEach(async () => {
    platform = (await import('react-native')).Platform as { OS: string };
    os = platform.OS;
    platform.OS = 'ios';
    ios.modules = full;
    ios.available = true;
    ios.signIn.mockReset();
  });
  afterEach(() => { platform.OS = os; });

  it('no iPhone a Apple vem primeiro e o Google logo abaixo', async () => {
    await render();
    await vi.waitFor(() => expect(labels().slice(0, 2)).toEqual(['fixture-apple', m.login_google()]));
    expect(el.textContent).toContain(m.login_or());
  });

  it.each([
    ['app instalado antes dos módulos', { ExponentConstants: { manifest: { ios: {} } } }, true],
    ['IPA do SideStore, com o módulo e sem a permissão', { ...full, ExponentConstants: { manifest: { ios: {} } } }, true],
    ['sistema que diz não ter a Apple', full, false],
  ])('%s mostra só o e-mail', async (_case, modules, available) => {
    ios.modules = modules;
    ios.available = available;
    await render();
    await withoutApple();
    expect(button('fixture-apple')).toBeUndefined();
    expect(button(m.login_google())).toBeUndefined();
    expect(el.textContent).not.toContain(m.login_or());
    expect(el.querySelector(`input[aria-label="${m.login_your_email()}"]`)).toBeTruthy();
  });

  it('o Android continua só com o Google', async () => {
    platform.OS = 'android';
    await render();
    await withoutApple();
    expect(button(m.login_google())).toBeTruthy();
    expect(button('fixture-apple')).toBeUndefined();
  });

  it('fechar a folha da Apple não mostra erro', async () => {
    ios.signIn.mockRejectedValue(Object.assign(new Error('fixture-cancel'), { code: 'ERR_REQUEST_CANCELED' }));
    await render();
    await vi.waitFor(() => expect(button('fixture-apple')).toBeTruthy());
    await click('fixture-apple');
    await vi.waitFor(() => expect(ios.signIn).toHaveBeenCalled());
    await vi.waitFor(() => expect(button(m.login_google())!.disabled).toBe(false));
    expect(el.querySelector('[role="alert"]')).toBeNull();
  });

  it('e-mail que já tem conta fica preenchido, com o que fazer', async () => {
    ios.signIn.mockResolvedValue({ identityToken: 'id-token', authorizationCode: 'auth-code', email: 'ana@example.com' });
    await render();
    await vi.waitFor(() => expect(button('fixture-apple')).toBeTruthy());
    await click('fixture-apple');
    await vi.waitFor(() => expect(el.textContent).toContain(m.login_apple_email_taken()));
    expect((el.querySelector(`input[aria-label="${m.login_your_email()}"]`) as HTMLInputElement).value).toBe('ana@example.com');
    expect(useConnect.getState().account).toBeNull();
  });
});

describe('entrar no Hangar', () => {
  const sentCodes = () => vi.mocked(fetch).mock.calls.filter(([input]) => new URL(String(input)).pathname === '/v1/login/email').length;
  const startCode = async (email: string) => {
    await render();
    await type(m.login_your_email(), email);
    await click(m.login_continue());
  };

  it('o código do e-mail entra ao completar os seis dígitos, sem outro toque', async () => {
    await startCode('ana@example.com');
    await vi.waitFor(() => expect(el.textContent).toContain(m.login_code_sent({ email: 'ana@example.com' })));
    await type(m.connect_email_code(), '000000');
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_email_code_wrong()));
    expect(useConnect.getState().account).toBeNull();
    await type(m.connect_email_code(), '123456');
    await vi.waitFor(() => expect(useConnect.getState().account).toMatchObject({ name: 'k3x9', token: 'code-token' }));
  });

  it('convidado cai na senha, com o motivo e o e-mail preenchido, sem código enviado', async () => {
    lookup = () => json({ kind: 'guest', hosts: ['notebook.acme.hangar.dev.br'] });
    await startCode('ana@casa.com');
    await vi.waitFor(() => expect(el.textContent).toContain(m.login_guest_needs_password()));
    expect((el.querySelector(`input[aria-label="${m.login_account_or_user()}"]`) as HTMLInputElement).value).toBe('ana@casa.com');
    expect(sentCodes()).toBe(0);
  });

  it('serviço sem a entrada pelo código cai na senha', async () => {
    codeSupported = false;
    await startCode('ana@example.com');
    await vi.waitFor(() => expect(el.querySelector(`input[aria-label="${m.login_senha()}"]`)).toBeTruthy());
  });

  it('abre com o e-mail e as outras formas recolhidas, que abrem num toque', async () => {
    await render();
    expect(el.textContent).toContain(m.login_hangar_title());
    expect(el.querySelector(`input[aria-label="${m.login_your_email()}"]`)).toBeTruthy();
    expect(button(m.login_with_password())).toBeUndefined();
    expect(button(m.login_qr())).toBeUndefined();
    expect(button(m.login_address_token())).toBeUndefined();

    await click(m.login_other_ways());
    for (const label of [m.login_qr(), m.login_address_token(), m.mobile_share_invite_open()]) {
      expect(button(label), label).toBeTruthy();
    }
    await click(m.login_address_token());
    expect(el.querySelector(`input[aria-label="${m.sessao_url_servidor()}"]`)).toBeTruthy();
    expect(button(m.mobile_sync_login_open()), 'endereço + usuário e senha continua lá dentro').toBeTruthy();
  });

  it('sem servidores, as outras formas trazem a demonstração, que abre a lista com ela', async () => {
    await render();
    await click(m.login_other_ways());
    expect(el.textContent).toContain(m.mobile_demo_open_hint());
    await click(m.mobile_demo_open());
    expect(hasDemo(useServers.getState().servers)).toBe(true);
    expect(mocks.replace).toHaveBeenCalledWith('/');
  });

  it('com servidores, a demonstração não aparece', async () => {
    await setup([{ id: 'pc1', label: 'fixture-pc', baseUrl: 'https://pc1.test', token: 't' }]);
    await render();
    expect(button(m.mobile_demo_open())).toBeUndefined();
    await click(m.login_other_ways());
    expect(button(m.login_qr())).toBeTruthy();
    expect(button(m.mobile_demo_open())).toBeUndefined();
  });

  it('conta entra e mostra "Liberar este celular" enquanto espera a liberação', async () => {
    await render();
    await signIn('acme', 'fixture-right');
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_release_title()));
    await vi.waitFor(() => expect(el.textContent).toContain('ana@example.com'));
  });

  it('conta liberada mostra as máquinas dela', async () => {
    deviceStatus = 'approved';
    await render();
    await signIn('acme', 'fixture-right');
    // O registro nasce pendente; a releitura da tela de máquinas acha a liberação.
    await vi.waitFor(() => {
      expect(el.textContent).toContain('fixture-pc');
      expect(el.textContent).not.toContain(m.connect_release_title());
    });
    expect(el.textContent).toContain(m.connect_entered_title());
    expect(el.textContent).toContain(m.connect_row_when_on());
  });

  it('convidada vê as máquinas liberadas, marca e entra nelas', async () => {
    lookup = () => json({ kind: 'guest', hosts: ['notebook.acme.hangar.dev.br'] });
    await render();
    await signIn('Ana.Silva', 'fixture-right');
    await vi.waitFor(() => expect(el.textContent).toContain(m.login_guest_machines()));
    expect(el.textContent).toContain(m.login_guest_tag());
    expect(el.textContent).toContain('ana.silva');
    expect(el.textContent).toContain(m.login_guest_owner({ owner: 'acme' }));
    expect(el.textContent).toContain(m.login_guest_hint());
    const sent = vi.mocked(fetch).mock.calls.filter(([input]) => new URL(String(input)).origin === CONNECT_SERVICE_URL);
    expect(sent.map(([, init]) => String(init?.body ?? '')).some((body) => body.includes('fixture-right')), 'a senha dela não vai ao serviço').toBe(false);

    await click(m.login_guest_enter_one());
    expect(useServers.getState().servers.map((s) => [s.label, s.baseUrl])).toEqual([['notebook', GUEST_HOST]]);
    expect(mocks.replace).toHaveBeenCalledWith('/');
  });

  it('desmarcar a única máquina trava o botão de entrar', async () => {
    lookup = () => json({ kind: 'guest', hosts: ['notebook.acme.hangar.dev.br'] });
    await render();
    await signIn('ana.silva', 'fixture-right');
    await vi.waitFor(() => expect(button('notebook')).toBeTruthy());
    await act(async () => button('notebook')!.click());
    expect(button(m.login_guest_enter_many({ n: '0' }))?.disabled).toBe(true);
  });

  it.each([
    ['nome desconhecido', () => json({ kind: 'none' }), 'fixture-right'],
    ['senha da conta errada', () => json({ kind: 'account' }), 'fixture-bad'],
    ['senha da convidada errada', () => json({ kind: 'guest', hosts: ['notebook.acme.hangar.dev.br'] }), 'fixture-bad'],
  ])('%s mostra o erro único', async (_case, answer, password) => {
    lookup = answer;
    await render();
    await signIn('acme', password);
    await vi.waitFor(() => expect(el.textContent).toContain(m.login_credentials_mismatch()));
    expect(el.textContent).not.toContain(m.login_guest_machines());
  });

  it('sem rede, o erro diz que foi a rede', async () => {
    lookup = () => { throw new TypeError('fixture-network'); };
    await render();
    await signIn('acme', 'fixture-right');
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_error_network()));
    expect(el.textContent).not.toContain(m.login_credentials_mismatch());
  });

  it('"Criar conta grátis" abre o Connect direto no formulário de criar', async () => {
    await render();
    await click(m.login_other_ways());
    await click(m.connect_create_free());
    expect(mocks.push).toHaveBeenCalledWith('/connect?mode=create');
  });

  it('convidada entra sem guardar conta do Connect', async () => {
    lookup = () => json({ kind: 'guest', hosts: ['notebook.acme.hangar.dev.br'] });
    await render();
    await signIn('ana.silva', 'fixture-right');
    await vi.waitFor(() => expect(button(m.login_guest_enter_one())).toBeTruthy());
    await click(m.login_guest_enter_one());
    expect(mocks.replace).toHaveBeenCalledWith('/');
    expect(useConnect.getState().account).toBeNull();
    expect(mocks.vault.has(ACCOUNT_KEY)).toBe(false);
  });

  it('convidada que sai da lista volta ao formulário com a senha limpa', async () => {
    lookup = () => json({ kind: 'guest', hosts: ['notebook.acme.hangar.dev.br'] });
    await render();
    await signIn('ana.silva', 'fixture-right');
    await vi.waitFor(() => expect(button(m.contas_sair())).toBeTruthy());
    await click(m.contas_sair());
    const field = el.querySelector(`input[aria-label="${m.login_senha()}"]`) as HTMLInputElement;
    expect(field).toBeTruthy();
    expect(field.value).toBe('');
  });

  it('conta esperando a liberação já mostra "Sair", e sair volta ao formulário com a senha limpa', async () => {
    await render();
    await signIn('acme', 'fixture-right');
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_release_title()));
    expect(button(m.connect_sign_out()), 'sair à mostra na espera').toBeTruthy();
    await click(m.connect_sign_out());
    await vi.waitFor(() => expect(el.querySelector(`input[aria-label="${m.login_senha()}"]`)).toBeTruthy());
    expect((el.querySelector(`input[aria-label="${m.login_senha()}"]`) as HTMLInputElement).value).toBe('');
    expect(mocks.vault.has(ACCOUNT_KEY)).toBe(false);
  });

  it('conta liberada: o computador entra sozinho, e Continuar segue para o app', async () => {
    deviceStatus = 'approved';
    machineList = [{ machine_id: 'pc2', name: 'fixture-pc2', host: 'pc2.acme.hangar.dev.br', online: true }];
    await render();
    await signIn('acme', 'fixture-right');
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_row_connected()), { timeout: 5000 });
    expect(useServers.getState().servers.map((s) => s.baseUrl)).toContain(MACHINE_HOST);
    expect(mocks.replace).not.toHaveBeenCalled();

    await click(m.login_continue());
    expect(mocks.replace).toHaveBeenCalledWith('/');
  });

  it('"Esqueci a senha" manda o código pelo e-mail e entra na conta com o nome que o serviço devolveu', async () => {
    await render();
    await openPassword();
    await click(m.connect_forgot_password());
    await type(m.connect_reset_login(), 'ana@example.com');
    await click(m.connect_reset_send());
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_reset_sent()));
    // O serviço não manda outro código enquanto o primeiro vale: reenviar não faria nada.
    expect(button(m.connect_email_resend())).toBeUndefined();
    await type(m.connect_email_code(), '123456');
    await type(m.connect_reset_new_password(), 'new-long-password');
    await click(m.comum_confirmar());

    await vi.waitFor(() => expect(el.textContent).toContain('ana@example.com'));
    const sent = vi.mocked(fetch).mock.calls.map(([input, init]) => [new URL(String(input)).pathname, String(init?.body ?? '')]);
    expect(sent).toContainEqual(['/v1/accounts/password-reset', JSON.stringify({ login: 'ana@example.com' })]);
    expect(JSON.parse(mocks.vault.get(ACCOUNT_KEY)!)).toMatchObject({ name: 'acme', token: 'reset-token' });
  });

  it('"Esqueci a senha" de convidada manda pedir ao dono e não pede código', async () => {
    lookup = () => json({ kind: 'guest', hosts: ['notebook.acme.hangar.dev.br'] });
    await render();
    await openPassword();
    await click(m.connect_forgot_password());
    await type(m.connect_reset_login(), 'ana.silva');
    await click(m.connect_reset_send());
    await vi.waitFor(() => expect(el.textContent).toContain(m.connect_reset_guest()));
    expect(el.querySelector(`input[aria-label="${m.connect_email_code()}"]`)).toBeNull();
    expect(vi.mocked(fetch).mock.calls.some(([input]) => new URL(String(input)).pathname === '/v1/accounts/password-reset')).toBe(false);
  });

  it('conta que caiu por 401 deixa o aviso na entrada', async () => {
    useConnect.setState({ notice: m.connect_session_ended() });
    await render();
    expect(el.querySelector(`input[aria-label="${m.login_your_email()}"]`)).toBeTruthy();
    expect(el.textContent).toContain(m.connect_session_ended());
  });

  it('endereço com token que a máquina recusa deixa no cofre a entrada ilegível do mesmo endereço', async () => {
    const saved = { servers: [{ id: 'note', label: 'Notebook', baseUrl: 'http://10.0.0.9:8765', token: 7 }], activeId: null };
    mocks.vault.set('cp_servers_v1', JSON.stringify(saved));
    await useServers.getState().load();
    vi.mocked(fetch).mockImplementation(async () => json({}, 401));
    await render();
    await click(m.login_other_ways());
    await click(m.login_address_token());
    await type(m.sessao_url_servidor(), 'http://10.0.0.9:8765');
    await type(m.sessao_token(), 'fixture-wrong-token');
    await click(m.login_conectar());
    await vi.waitFor(() => expect(el.textContent).toContain(m.login_url_token_invalidos()));
    await vi.waitFor(() => expect(JSON.parse(mocks.vault.get('cp_servers_v1')!)).toEqual(saved));
    expect(mocks.replace).not.toHaveBeenCalled();
  });

  it('QR, convite e endereço com token abrem os caminhos de antes', async () => {
    await render();
    await click(m.login_other_ways());
    expect(el.textContent).not.toContain('fixture-qr-scanner');
    await click(m.login_qr());
    expect(el.textContent).toContain('fixture-qr-scanner');

    expect(el.textContent).not.toContain('fixture-invite-panel');
    await click(m.mobile_share_invite_open());
    expect(el.textContent).toContain('fixture-invite-panel');

    await click(m.login_address_token());
    expect(el.querySelector(`input[aria-label="${m.sessao_url_servidor()}"]`)).toBeTruthy();
    expect(el.querySelector(`input[aria-label="${m.sessao_token()}"]`)).toBeTruthy();
  });
});
