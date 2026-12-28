import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { _resetRotasForTests, configureApi, configureDiag, definirArmazem, intlLocale, type AccountDevice, type ConnectMachine, type Server } from '@hangar/core';

const vault = vi.hoisted(() => new Map<string, string>());
// Chave aqui: o cofre falha ao ler ou gravar só ela.
const broken = vi.hoisted(() => ({ read: new Set<string>(), write: new Set<string>(), hang: new Set<string>(), hangWrite: new Set<string>() }));
vi.mock('expo-secure-store', () => ({
  getItemAsync: async (key: string) => {
    if (broken.hang.has(key)) return new Promise<never>(() => {});
    if (broken.read.has(key)) throw new Error('cofre');
    return vault.get(key) ?? null;
  },
  setItemAsync: async (key: string, value: string) => {
    if (broken.hangWrite.has(key)) return new Promise<never>(() => {});
    if (broken.write.has(key)) throw new Error('cofre');
    vault.set(key, value);
  },
  deleteItemAsync: async (key: string) => { vault.delete(key); },
}));
vi.mock('expo-constants', () => ({ default: { deviceName: 'fixture-phone' } }));
// A fronteira nativa do iPhone: os módulos do binário, a folha da Apple e a do Google.
const ios = vi.hoisted(() => ({ modules: {} as Record<string, unknown>, signIn: vi.fn(), session: vi.fn() }));
vi.mock('expo', () => ({ requireOptionalNativeModule: (name: string) => ios.modules[name] ?? null }));
vi.mock('expo-apple-authentication', () => ({ isAvailableAsync: async () => true, signInAsync: ios.signIn, AppleAuthenticationScope: { FULL_NAME: 0, EMAIL: 1 } }));
vi.mock('expo-web-browser', () => ({ openAuthSessionAsync: ios.session }));

import { Linking, Platform } from 'react-native';
import { useServers } from '../../stores/servers';
import { prefs } from '../../stores/prefs';
import { savePendingGoogle } from './googleLogin';
import { accessRequests, accountPhones, CONNECT_SERVICE_URL, deviceLegend, legendText, machineLegend, machineStatus, missingMachines, newDeviceNotices, requestLegend, since,
  testGroup, useConnect } from './connectStore';
import * as m from '@hangar/core/src/paraglide/messages';
import codes from '../../../../packages/core/src/installCode.fixtures.json';

const ACCOUNT_KEY = 'cp_connect_account_v1';
const MACHINE_URL = 'https://pc1.acme.hangar.dev.br';
const online: ConnectMachine = { machine_id: 'pc1', name: 'pc1', host: 'pc1.acme.hangar.dev.br', online: true };
const offline: ConnectMachine = { ...online, online: false };
const entry: Server = { id: 'pc1', label: 'pc1', baseUrl: MACHINE_URL, token: 'device-token', credential: 'device', deviceId: 'dev1' };

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const empty = () => new Response(null, { status: 204 });

type Call = { url: URL; method: string; body: Record<string, unknown> | undefined; auth: string | null; device: string | null };
// `device`: o status deste aparelho na conta (`GET /v1/devices/{id}`); `rows`: a lista de aparelhos da conta.
type Overrides = { statuses?: unknown[]; machines?: ConnectMachine[]; rows?: unknown[]; device?: string; route?: (call: Call) => Response | undefined };

function network({ statuses = [], machines = [online], rows = [], device = 'pending', route }: Overrides = {}) {
  const calls: Call[] = [];
  vi.stubGlobal('fetch', vi.fn(async (input: string, init?: RequestInit) => {
    const headers = new Headers(init?.headers);
    const call: Call = { url: new URL(input), method: init?.method ?? 'GET', body: init?.body ? JSON.parse(String(init.body)) : undefined,
      auth: headers.get('Authorization'), device: headers.get('X-Hangar-Device') && `${headers.get('X-Hangar-Device')}:${headers.get('X-Hangar-Device-Secret')}` };
    calls.push(call);
    const { pathname, origin } = call.url;
    const custom = route?.(call);
    if (custom) return custom;
    if (origin === CONNECT_SERVICE_URL) {
      if (pathname === '/v1/devices' && call.method === 'POST') return json({ device_id: 'ad1', device_secret: 'ad-secret', status: 'pending' }, 201);
      if (pathname === '/v1/devices') return json(rows);
      if (pathname.startsWith('/v1/devices/') && call.method === 'GET') return json({ status: device });
      if (pathname.startsWith('/v1/devices/')) return call.method === 'DELETE' ? empty() : json({ status: 'approved' });
      if (pathname === '/v1/machines') return json(machines);
      if (pathname.endsWith('/devices')) return json({ url: MACHINE_URL, ticket: '{"nonce":"n"}', signature: 'c2ln' });
      if (pathname === '/v1/sessions' && call.method === 'DELETE') return empty();
      if (pathname === '/v1/accounts/password') return empty();
      return json({ token: 'account-token' });
    }
    if (pathname === '/api/connect/redeem') return json({ device_id: 'dev1', status: 'pending' }, 202);
    if (pathname === '/api/connect/redeem/status') return json(statuses.shift() ?? { status: 'pending' });
    if (pathname === '/api/connect/account-devices/self') return json({ status: 'approved' });
    return json({ identificador: 'pc1', lan_url: '' });
  }));
  return calls;
}

const settle = () => new Promise<void>((resolve) => setImmediate(resolve));
// Cada passo cede ao laço real: o pedido seguinte só é agendado depois que a resposta foi lida.
async function elapse(ms: number, step = 500) {
  for (let spent = 0; spent < ms; spent += step) await vi.advanceTimersByTimeAsync(step);
}
const connect = () => useConnect.getState();
const accountLookup = ({ url }: Call) => (url.pathname === '/v1/lookup' ? json({ kind: 'account' }) : undefined);
const open = (name = 'acme', token = 'account-token') => connect().adoptAccount({ serviceUrl: CONNECT_SERVICE_URL, token, name });
const servers = () => useServers.getState().servers;

async function seed(list: Server[]) {
  vault.set('cp_servers_v1', JSON.stringify({ servers: list, activeId: list[0]?.id ?? null }));
  await useServers.getState().load();
}

beforeEach(async () => {
  vault.clear();
  prefs.clearAll();
  broken.read.clear();
  broken.write.clear();
  broken.hang.clear();
  broken.hangWrite.clear();
  _resetRotasForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized: vi.fn(), origin: null,
    createEventSource: () => { throw new Error('sem SSE'); } });
  await useServers.getState().load();
  useConnect.setState(useConnect.getInitialState(), true);
});
afterEach(() => {
  definirArmazem(null);
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe('conta do Connect', () => {
  it('stores the account token only in the secure store', async () => {
    const stored = vi.fn();
    definirArmazem({ getItem: () => null, setItem: stored, removeItem: vi.fn() });
    network({ route: accountLookup });

    await connect().signInAnywhere(' acme ', 'long-password');
    await settle();

    expect(JSON.parse(vault.get(ACCOUNT_KEY)!)).toEqual({ serviceUrl: CONNECT_SERVICE_URL, token: 'account-token', name: 'acme' });
    expect(JSON.stringify(stored.mock.calls)).not.toContain('account-token');
    expect(JSON.stringify(servers())).not.toContain('account-token');
    expect(vault.get(ACCOUNT_KEY)).not.toContain('long-password');

    useConnect.setState(useConnect.getInitialState(), true);
    await connect().load();
    expect(connect().account?.token).toBe('account-token');
  });

  it.each([
    ['JSON fora da forma', JSON.stringify({ serviceUrl: CONNECT_SERVICE_URL, name: 'acme' })],
    ['JSON quebrado', '{'],
  ])('conta guardada ilegível (%s) vai ao diário e avisa, sem entrar', async (_case, raw) => {
    const events: { codigo?: string }[] = [];
    configureDiag({ registrar: (event) => { events.push(event); }, novoReq: () => '' });
    vault.set(ACCOUNT_KEY, raw);
    await connect().load();
    expect(connect()).toMatchObject({ ready: true, account: null, notice: m.connect_error_vault() });
    expect(events.map((event) => event.codigo)).toEqual(['connect_account_unreadable']);
  });

  it('sem conta guardada não avisa nada', async () => {
    const events: unknown[] = [];
    configureDiag({ registrar: (event) => { events.push(event); }, novoReq: () => '' });
    await connect().load();
    expect(connect()).toMatchObject({ ready: true, account: null, notice: '' });
    expect(events).toEqual([]);
  });

  it('não entra quando o cofre recusa guardar o token', async () => {
    network();
    const set = vi.spyOn(vault, 'set').mockImplementation(() => { throw new Error('fixture-vault'); });
    await expect(open()).rejects.toThrow(m.connect_error_vault());
    set.mockRestore();
    expect(connect().account).toBeNull();
  });

  it('diz o que houve com nome ou e-mail já usados', async () => {
    network({ route: () => json({}, 409) });
    await expect(connect().signUp('acme', 'long-password', 'ana@example.com')).rejects.toThrow(m.connect_error_name_taken());
    network({ route: () => json({ error: 'x', reason: 'email_taken' }, 409) });
    await expect(connect().signUp('acme', 'long-password', 'ana@example.com')).rejects.toThrow(m.connect_email_taken());
  });

  it('entrar por e-mail guarda o nome canônico devolvido pelo serviço', async () => {
    network({
      route: ({ url }) => {
        if (url.pathname === '/v1/lookup') return json({ kind: 'account' });
        if (url.pathname === '/v1/sessions') return json({ token: 'account-token', name: 'acme' });
        return undefined;
      },
    });
    expect(await connect().signInAnywhere('Ana@Example.com', 'long-password')).toEqual({ kind: 'account' });
    expect(connect().account?.name).toBe('acme');
  });

  it('volta ao login quando a sessão da conta acabou', async () => {
    network();
    await open();
    await settle();
    network({ route: () => json({}, 401) });

    await connect().refreshMachines();

    expect(connect().account).toBeNull();
    expect(connect().notice).toBe(m.connect_session_ended());
    expect(vault.has(ACCOUNT_KEY)).toBe(false);
  });

  it('signs out without removing added servers', async () => {
    await seed([entry]);
    network();
    await open();
    await settle();

    await connect().signOut();

    expect(connect().account).toBeNull();
    expect(vault.has(ACCOUNT_KEY)).toBe(false);
    expect(servers().map((s) => s.id)).toEqual(['pc1']);
  });

  it('ends every session and changes the password', async () => {
    const calls = network();
    await open();
    await settle();

    await connect().changePassword('long-password', 'new-long-password');
    expect(calls.find((call) => call.url.pathname === '/v1/accounts/password')).toMatchObject({
      method: 'POST', auth: 'Bearer account-token', body: { old_password: 'long-password', new_password: 'new-long-password' } });
    expect(connect().account?.token).toBe('account-token');

    await connect().endSessions();
    expect(calls.find((call) => call.url.pathname === '/v1/sessions' && call.method === 'DELETE')?.auth).toBe('Bearer account-token');
    expect(connect().account).toBeNull();
    expect(connect().notice).toBe(m.connect_sessions_ended());
    expect(vault.has(ACCOUNT_KEY)).toBe(false);
  });

  it('a lista mais nova vence uma resposta atrasada, e máquina igual mantém o mesmo objeto', async () => {
    network();
    await open();
    await settle();
    const kept = connect().machines![0];
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    let reads = 0;
    vi.stubGlobal('fetch', vi.fn(async (input: string) => {
      if (new URL(input).pathname !== '/v1/machines') return json({});
      if (++reads === 1) { await gate; return json([offline]); }
      return json([online]);
    }));

    const late = connect().refreshMachines();
    await connect().refreshMachines();
    expect(connect().loadingMachines).toBe(false);
    expect(connect().machines![0]).toBe(kept);
    release();
    await late;

    expect(connect().machines).toEqual([online]);
    expect(connect().loadingMachines).toBe(false);
  });

  it('quem pediu a lista só ouve o fim quando a leitura mais nova acaba', async () => {
    network();
    await open();
    await settle();
    const gates: (() => void)[] = [];
    vi.stubGlobal('fetch', vi.fn(async (input: string) => {
      if (new URL(input).pathname !== '/v1/machines') return json({});
      await new Promise<void>((resolve) => gates.push(resolve));
      return json([offline]);
    }));

    let pullDone = false;
    const pull = connect().refreshMachines().then(() => { pullDone = true; });
    await settle();
    void connect().refreshMachines();
    await settle();
    gates[0]();
    await settle();
    expect(pullDone).toBe(false);
    expect(connect().loadingMachines).toBe(true);
    gates[1]();
    await pull;
    expect(connect().loadingMachines).toBe(false);
  });

  it('troca de senha sem conta é erro, não sucesso', async () => {
    await expect(connect().changePassword('long-password', 'new-long-password')).rejects.toThrow(m.connect_session_ended());
  });

  it('sair da conta leva junto os pedidos e aparelhos que ela mostrava', async () => {
    network();
    await open();
    await settle();
    useConnect.setState({ entries: { pc1: { phase: 'failed', error: 'x' } }, devices: { rows: [], error: '' } });

    await connect().signOut();

    expect(connect().entries).toEqual({});
    expect(connect().devices).toEqual({ rows: null, error: '' });
    expect(connect().device).toBeNull();
  });

  it('senha atual errada não derruba a conta', async () => {
    network({ route: ({ url }) => (url.pathname === '/v1/accounts/password' ? json({}, 401) : undefined) });
    await open();
    await settle();

    await expect(connect().changePassword('wrong-password', 'new-long-password')).rejects.toThrow(m.connect_error_wrong_password());
    expect(connect().account).not.toBeNull();
  });
});

describe('e-mail e recuperação da senha', () => {
  const at = (path: string, response: Response) => ({ url }: Call) => (url.pathname === path ? response : undefined);

  it('criar conta leva o e-mail e só abre a conta depois da etapa do código', async () => {
    const calls = network({ route: at('/v1/accounts/email', json({ email: null, pending: 'ana@example.com' })) });

    const created = await connect().signUp(' Acme ', 'long-password', ' ana@example.com ');
    expect(calls.find((call) => call.url.pathname === '/v1/accounts')?.body).toEqual({ name: 'acme', password: 'long-password', email: 'ana@example.com' });
    expect(created).toEqual({ serviceUrl: CONNECT_SERVICE_URL, token: 'account-token', name: 'acme' });
    expect(connect().account).toBeNull();
    expect(vault.has(ACCOUNT_KEY)).toBe(false);

    await connect().adoptAccount(created);
    await connect().refreshEmail();
    expect(connect().account?.name).toBe('acme');
    expect(connect().email).toEqual({ email: null, pending: 'ana@example.com' });
  });

  it.each([
    ['senha atual errada', json({}, 401), () => m.connect_error_wrong_password()],
    ['e-mail inválido', json({ error: 'x', reason: 'email_invalid' }, 422), () => m.connect_email_invalid()],
    ['envio fora do ar', json({ error: 'x', reason: 'email_unavailable' }, 503), () => m.connect_email_unavailable()],
  ])('trocar o e-mail com %s diz o motivo', async (_case, answer, message) => {
    network({ route: at('/v1/accounts/email', answer) });
    await expect(connect().changeEmail('acme', 'long-password', 'ana@example.com')).rejects.toThrow(message());
  });

  it('e-mail confirmado relê também os ajustes: o Google do antigo pode ter saído', async () => {
    const google = { email: 'ana@example.com', removable: false };
    let settings = { require_approval: false, has_password: true, google_available: true, google: google as typeof google | null };
    network({ route: ({ url }) => {
      if (url.pathname === '/v1/accounts/settings') return json(settings);
      if (url.pathname === '/v1/accounts/email/confirm') { settings = { ...settings, google: null }; return new Response(null, { status: 204 }); }
      return undefined;
    } });
    await open();
    await connect().refreshSettings();
    expect(connect().settings?.google).toEqual(google);
    await connect().confirmEmail('acme', '123456');
    expect(connect().settings?.google).toBeNull();
  });

  it.each([
    ['código errado ou vencido', json({}, 401), () => m.connect_email_code_wrong()],
    ['e-mail já confirmado por outra conta', json({ error: 'x', reason: 'email_taken' }, 409), () => m.connect_email_taken()],
  ])('confirmar com %s diz o motivo', async (_case, answer, message) => {
    network({ route: at('/v1/accounts/email/confirm', answer) });
    await expect(connect().confirmEmail('acme', '123456')).rejects.toThrow(message());
  });

  it('serviço sem as rotas de e-mail: a leitura não vira erro, e as ações dizem que o e-mail está fora do ar', async () => {
    const missing = () => json({}, 404);
    network({ route: ({ url }) => (url.pathname.startsWith('/v1/accounts/') || url.pathname === '/v1/lookup' ? missing() : undefined) });
    await open();
    await connect().refreshEmail();
    expect(connect()).toMatchObject({ email: null, emailError: '', emailSupported: false });

    await expect(connect().changeEmail('acme', 'long-password', 'ana@example.com')).rejects.toThrow(m.connect_email_unavailable());
    await expect(connect().confirmEmail('acme', '123456')).rejects.toThrow(m.connect_email_unavailable());
    await expect(connect().requestReset('acme')).rejects.toThrow(m.connect_email_unavailable());
    await expect(connect().confirmReset('acme', '123456', 'new-long-password')).rejects.toThrow(m.connect_email_unavailable());
  });

  it('convidada não pede código: a senha dela é trocada pelo dono', async () => {
    const calls = network({ route: at('/v1/lookup', json({ kind: 'guest', hosts: ['notebook.acme.hangar.dev.br'] })) });
    await expect(connect().requestReset('ana.silva')).rejects.toThrow(m.connect_reset_guest());
    expect(calls.some((call) => call.url.pathname === '/v1/accounts/password-reset')).toBe(false);
  });

  it.each([['account'], ['none']])('nome que o serviço diz %s recebe o mesmo pedido de código', async (kind) => {
    const calls = network({ route: (call) => at('/v1/lookup', json({ kind }))(call) ?? at('/v1/accounts/password-reset', new Response(null, { status: 202 }))(call) });
    await connect().requestReset(' Ana@Example.com ');
    expect(calls.find((call) => call.url.pathname === '/v1/accounts/password-reset')?.body).toEqual({ login: 'ana@example.com' });
  });

  it('a senha trocada pelo código abre a conta com o nome que o serviço devolveu', async () => {
    const calls = network({ route: at('/v1/accounts/password-reset/confirm', json({ token: 'reset-token', name: 'acme' })) });
    await connect().confirmReset('ana@example.com', ' 123456 ', 'new-long-password');
    await settle();
    expect(calls.find((call) => call.url.pathname === '/v1/accounts/password-reset/confirm')?.body)
      .toEqual({ login: 'ana@example.com', code: '123456', new_password: 'new-long-password' });
    expect(connect().account).toEqual({ serviceUrl: CONNECT_SERVICE_URL, token: 'reset-token', name: 'acme' });
    expect(JSON.parse(vault.get(ACCOUNT_KEY)!).name).toBe('acme');
  });

  it.each([
    ['senha fora da regra', json({}, 422), () => m.connect_password_help()],
    ['código errado', json({}, 401), () => m.connect_email_code_wrong()],
  ])('recuperar com %s diz o motivo e não abre a conta', async (_case, answer, message) => {
    network({ route: at('/v1/accounts/password-reset/confirm', answer) });
    await expect(connect().confirmReset('acme', '123456', 'short')).rejects.toThrow(message());
    expect(connect().account).toBeNull();
  });
});

describe('máquinas da conta', () => {
  beforeEach(async () => {
    network();
    await open();
    await settle();
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
  });

  it('shows an offline machine without adding it', async () => {
    const calls = network({ machines: [offline] });
    await connect().refreshMachines();

    expect(await connect().enter(offline)).toBeNull();

    expect(connect().machines).toEqual([offline]);
    expect(calls.some((call) => call.url.pathname.endsWith('/devices'))).toBe(false);
    expect(servers()).toEqual([]);
  });

  it('shows the waiting state until the machine approves', async () => {
    network({ statuses: [{ status: 'pending' }, { status: 'approved', token: 'device-token' }] });

    const entering = connect().enter(online);
    await elapse(2500);
    expect(connect().entries.pc1).toEqual({ phase: 'waiting' });
    expect(servers()).toEqual([]);
    await elapse(5000);
    await entering;

    expect(connect().entries.pc1).toBeUndefined();
    expect(servers()).toHaveLength(1);
  });

  it('entra em todas com o mesmo id de instalação, guardado no cofre', async () => {
    const other: ConnectMachine = { machine_id: 'pc2', name: 'pc2', host: 'pc2.acme.hangar.dev.br', online: true };
    const calls = network({ machines: [online, other, { ...offline, machine_id: 'pc3', name: 'pc3', host: 'pc3.acme.hangar.dev.br' }],
      statuses: [{ status: 'approved', token: 'device-a' }, { status: 'approved', token: 'device-b' }],
      route: (call) => {
        const id = /^\/v1\/machines\/(\w+)\/devices$/.exec(call.url.pathname)?.[1];
        if (id) return json({ url: `https://${id}.acme.hangar.dev.br`, ticket: '{"nonce":"n"}', signature: 'c2ln' });
        const isPc2 = call.url.host === 'pc2.acme.hangar.dev.br' && !call.url.pathname.startsWith('/api/connect');
        return isPc2 ? json({ identificador: 'pc2', lan_url: '' }) : undefined;
      } });
    await connect().refreshMachines();

    const entering = Promise.all([connect().enter(online), connect().enter(other)]);
    await elapse(6000);
    await entering;

    const redeems = calls.filter((call) => call.url.pathname === '/api/connect/redeem');
    expect(redeems.map((call) => call.url.host).sort()).toEqual(['pc1.acme.hangar.dev.br', 'pc2.acme.hangar.dev.br']);
    const ids = [...new Set(redeems.map((call) => call.body?.install_id))];
    expect(ids).toHaveLength(1);
    expect(ids[0]).toMatch(/^[A-Za-z0-9_-]{16,64}$/);
    expect(vault.get('cp_connect_install_id_v1')).toBe(ids[0]);
    expect(servers().map((s) => s.id).sort()).toEqual(['pc1', 'pc2']);
  });

  it('com o cofre falhando ou mudo, a entrada para com erro e não inventa outro id', async () => {
    const events: { evento: string; codigo?: string }[] = [];
    configureDiag({ registrar: (event) => { events.push(event); }, novoReq: () => '' });
    vault.set('cp_connect_install_id_v1', codes[0].install_id);
    const calls = network({ statuses: [{ status: 'approved', token: 'device-token' }] });
    for (const fault of [broken.read, broken.hang]) {
      fault.add('cp_connect_install_id_v1');
      const entering = connect().enter(online);
      await elapse(6000);
      expect(await entering).toBeNull();
      expect(connect().entries.pc1).toMatchObject({ phase: 'failed', error: m.connect_error_install_id() });
      fault.clear();
      useConnect.setState({ entries: {} });
    }
    expect(vault.get('cp_connect_install_id_v1')).toBe(codes[0].install_id);
    expect(calls.some((call) => call.url.pathname === '/api/connect/redeem')).toBe(false);
    expect(events.map((event) => event.codigo)).toEqual(['connect_install_id_unreadable', 'connect_install_id_unreadable']);
  });

  it('id guardado fora da regra do servidor é trocado por um novo, gravado e registrado', async () => {
    const events: { codigo?: string }[] = [];
    configureDiag({ registrar: (event) => { events.push(event); }, novoReq: () => '' });
    vault.set('cp_connect_install_id_v1', 'não vale');
    const calls = network({ statuses: [{ status: 'approved', token: 'device-token' }] });
    const entering = connect().enter(online);
    await elapse(6000);
    await entering;
    const saved = vault.get('cp_connect_install_id_v1');
    expect(saved).toMatch(/^[A-Za-z0-9_-]{1,64}$/);
    expect(calls.find((call) => call.url.pathname === '/api/connect/redeem')?.body?.install_id).toBe(saved);
    expect(events.map((event) => event.codigo)).toEqual(['connect_install_id_invalid']);
  });

  it('adds a machine as a normal server', async () => {
    const calls = network({ statuses: [{ status: 'approved', token: 'device-token' }] });

    const entering = connect().enter(online);
    await elapse(6000);
    const saved = await entering;

    expect(saved).toMatchObject({ id: 'pc1', baseUrl: MACHINE_URL, token: 'device-token', credential: 'device', deviceId: 'dev1',
      connect: { url: MACHINE_URL, id: 'pc1' } });
    expect(servers()).toEqual([saved]);
    expect(useServers.getState().activeId).toBe('pc1');
    expect(calls.find((call) => call.url.pathname.endsWith('/devices'))?.body).toMatchObject({ device_name: 'fixture-phone' });
  });

  it('não troca a máquina em uso quando a aprovação chega', async () => {
    await seed([{ id: 'other', label: 'other', baseUrl: 'https://other.test', token: 'other-token' }]);
    network({ statuses: [{ status: 'approved', token: 'device-token' }] });

    const entering = connect().enter(online);
    await elapse(6000);
    await entering;

    expect(servers().map((s) => s.id)).toEqual(['other', 'pc1']);
    expect(useServers.getState().activeId).toBe('other');
  });

  it('renova a entrada de quem já tem a máquina por outro endereço, guardando a senha', async () => {
    await seed([{ id: 's1', label: 'apelido', baseUrl: 'https://pc1.tail.ts.net', token: 'owner-password', lan: { url: '', id: 'pc1' }, connectOff: true }]);
    network({ statuses: [{ status: 'approved', token: 'device-token' }] });

    const entering = connect().enter(online);
    await elapse(6000);
    await entering;

    expect(servers()).toHaveLength(1);
    expect(servers()[0]).toMatchObject({ id: 's1', label: 'apelido', baseUrl: 'https://pc1.tail.ts.net', token: 'device-token',
      credential: 'device', deviceId: 'dev1', ownerToken: 'owner-password', connect: { url: MACHINE_URL, id: 'pc1' } });
    expect(servers()[0].connectOff).toBeUndefined();
  });

  it.each([
    [{ status: 'denied' }, () => m.connect_error_denied()],
    [{ status: 'approved' }, () => m.connect_error_token_lost()],
  ])('diz o que houve e deixa pedir de novo: %j', async (answer, message) => {
    network({ statuses: [answer, { status: 'approved', token: 'device-token' }] });

    const refused = connect().enter(online);
    await elapse(6000);
    await refused;
    expect(connect().entries.pc1).toEqual({ phase: 'failed', error: message() });
    expect(servers()).toEqual([]);

    const again = connect().enter(online);
    await elapse(6000);
    await again;
    expect(connect().entries.pc1).toBeUndefined();
    expect(servers()).toHaveLength(1);
  });

  it('diz que o pedido venceu', async () => {
    network();
    const entering = connect().enter(online);
    await elapse(11 * 60_000, 3000);
    await entering;
    expect(connect().entries.pc1).toEqual({ phase: 'failed', error: m.connect_error_expired() });
  });

  it('não pede duas vezes enquanto espera', async () => {
    const calls = network({ statuses: [{ status: 'pending' }, { status: 'approved', token: 'device-token' }] });
    const entering = connect().enter(online);
    await elapse(500);

    expect(await connect().enter(online)).toBeNull();

    await elapse(6000);
    await entering;
    expect(calls.filter((call) => call.url.pathname === '/api/connect/redeem')).toHaveLength(1);
  });

  it('sem gerador seguro diz o motivo e não sai pedido', async () => {
    const calls = network();
    vi.stubGlobal('crypto', undefined);

    await connect().enter(online);

    expect(connect().entries.pc1).toEqual({ phase: 'failed', error: m.connect_error_secure_random() });
    expect(calls.some((call) => call.url.pathname.endsWith('/devices'))).toBe(false);
  });

  it('entra de novo numa entrada recusada, sem duplicar a máquina', async () => {
    await seed([{ ...entry, token: 'dead-token', deviceId: 'old', disabled: true }]);
    network({ statuses: [{ status: 'approved', token: 'device-token' }] });

    const entering = connect().reenter(servers()[0]);
    await elapse(6000);
    await entering;

    expect(servers()).toHaveLength(1);
    expect(servers()[0]).toMatchObject({ id: 'pc1', token: 'device-token', deviceId: 'dev1', disabled: false });
  });

  it('entra de novo numa entrada que voltou à senha e perdeu a rota do Connect', async () => {
    await seed([{ id: 's1', label: 'pc1', baseUrl: 'https://pc1.tail.ts.net', token: 'owner-password', connectOff: true, disabled: true,
      connectHost: 'pc1.acme.hangar.dev.br' }]);
    network({ statuses: [{ status: 'approved', token: 'device-token' }] });

    const entering = connect().reenter(servers()[0]);
    await elapse(6000);
    await entering;

    expect(connect().notice).toBe('');
    expect(servers().some((s) => s.token === 'device-token')).toBe(true);
  });

  it('a resposta de outra conta não marca a entrada da conta nova', async () => {
    network({ statuses: [{ status: 'denied' }] });
    const entering = connect().enter(online);
    await elapse(500);
    await connect().signOut();
    await open('other', 'other-token');

    await elapse(6000);
    await entering;

    expect(connect().account?.token).toBe('other-token');
    expect(connect().entries.pc1).toBeUndefined();
  });

  it('avisa quando a máquina recusada não é desta conta', async () => {
    await seed([{ ...entry, baseUrl: 'https://pc9.other.hangar.dev.br', disabled: true }]);
    await connect().reenter(servers()[0]);
    expect(connect().notice).toBe(m.connect_reenter_unknown({ name: 'pc1' }));
  });
});

describe('remover um computador da conta', () => {
  const other: Server = { id: 'pc9', label: 'pc9', baseUrl: 'https://pc9.tail.ts.net', token: 'owner-password' };
  beforeEach(async () => {
    network();
    await open();
    await settle();
  });

  it('apaga na conta com a credencial do aparelho, tira só o servidor dele e relê a lista', async () => {
    await seed([entry, other]);
    let removed = false;
    const calls = network({ route: (call) => {
      if (call.url.pathname === '/v1/machines/pc1' && call.method === 'DELETE') { removed = true; return empty(); }
      if (call.url.pathname === '/v1/machines') return json(removed ? [] : [online]);
      return undefined;
    } });
    await connect().refreshMachines();

    await connect().removeMachine(online);

    const remove = calls.find((call) => call.method === 'DELETE' && call.url.pathname === '/v1/machines/pc1');
    expect(remove?.device).toBe('ad1:ad-secret');
    expect(remove?.auth).toBe('Bearer account-token');
    expect(servers().map((server) => server.id)).toEqual(['pc9']);
    // A lista relida depois da remoção já não traz o computador.
    expect(calls.slice(calls.indexOf(remove!)).some((call) => call.method === 'GET' && call.url.pathname === '/v1/machines')).toBe(true);
    expect(connect().machines).toEqual([]);
  });

  it('acha o servidor pelo host do Connect, mesmo guardado por outro endereço', async () => {
    await seed([{ ...other, id: 'casa', baseUrl: 'https://casa.tail.ts.net', connectHost: online.host }, other]);
    network({ route: (call) => (call.method === 'DELETE' && call.url.pathname === '/v1/machines/pc1' ? empty() : undefined) });

    await connect().removeMachine(online);

    expect(servers().map((server) => server.id)).toEqual(['pc9']);
  });

  it('recusa do serviço vira a frase da tela e não tira o servidor', async () => {
    await seed([entry, other]);
    network({ route: (call) => (call.method === 'DELETE' && call.url.pathname === '/v1/machines/pc1' ? json({ error: 'eco' }, 503) : undefined) });

    await expect(connect().removeMachine(online)).rejects.toThrow(m.connect_error_unavailable());

    expect(servers().map((server) => server.id)).toEqual(['pc1', 'pc9']);
  });

  it('já fora da conta (404) conta como feito: tira o servidor dele e relê a lista', async () => {
    await seed([entry, other]);
    const calls = network({ route: (call) => {
      if (call.url.pathname === '/v1/machines/pc1' && call.method === 'DELETE') return json({ error: 'não encontrado', reason: null }, 404);
      if (call.url.pathname === '/v1/machines') return json([]);
      return undefined;
    } });

    await connect().removeMachine(online);

    expect(servers().map((server) => server.id)).toEqual(['pc9']);
    const remove = calls.findIndex((call) => call.method === 'DELETE' && call.url.pathname === '/v1/machines/pc1');
    expect(calls.slice(remove).some((call) => call.method === 'GET' && call.url.pathname === '/v1/machines')).toBe(true);
    expect(connect().machines).toEqual([]);
  });

  it('404 que não veio do serviço vira a frase da tela e não tira o servidor', async () => {
    await seed([entry, other]);
    network({ route: (call) => (call.method === 'DELETE' && call.url.pathname === '/v1/machines/pc1'
      ? new Response('<html>not found</html>', { status: 404 }) : undefined) });

    await expect(connect().removeMachine(online)).rejects.toThrow(m.connect_error_machine_remove_unavailable());

    expect(servers().map((server) => server.id)).toEqual(['pc1', 'pc9']);
  });

  it('sessão que o serviço recusou (401) derruba a conta e não tira o servidor', async () => {
    await seed([entry, other]);
    network({ route: (call) => (call.method === 'DELETE' && call.url.pathname === '/v1/machines/pc1' ? json({ error: 'sessão' }, 401) : undefined) });

    await expect(connect().removeMachine(online)).rejects.toThrow(m.connect_session_ended());

    expect(connect().account).toBeNull();
    expect(connect().notice).toBe(m.connect_session_ended());
    expect(vault.has(ACCOUNT_KEY)).toBe(false);
    expect(servers().map((server) => server.id)).toEqual(['pc1', 'pc9']);
  });
});

describe('aparelho da conta', () => {
  const DEVICE_KEY = 'cp_connect_device_v1';
  const saveDevice = () => vault.set(DEVICE_KEY, JSON.stringify({ name: 'acme', serviceUrl: CONNECT_SERVICE_URL, id: 'ad1', secret: 'ad-secret' }));
  const tickets = (calls: Call[]) => calls.filter((call) => /^\/v1\/machines\/\w+\/devices$/.test(call.url.pathname));
  const registers = (calls: Call[]) => calls.filter((call) => call.url.pathname === '/v1/devices' && call.method === 'POST');
  const vouches = (calls: Call[]) => calls.filter((call) => call.url.pathname === '/api/connect/account-devices/self');

  it('no login registra o aparelho, guarda id e segredo no cofre e, pendente, não entra em nada', async () => {
    const calls = network();
    await open();
    await settle();

    expect(connect().device).toEqual({ id: 'ad1', secret: 'ad-secret', status: 'pending' });
    expect(JSON.parse(vault.get(DEVICE_KEY)!)).toEqual({ name: 'acme', serviceUrl: CONNECT_SERVICE_URL, id: 'ad1', secret: 'ad-secret' });
    expect(JSON.parse(vault.get(ACCOUNT_KEY)!)).toEqual({ serviceUrl: CONNECT_SERVICE_URL, token: 'account-token', name: 'acme' });
    expect(registers(calls)[0]).toMatchObject({ auth: 'Bearer account-token', body: { name: 'fixture-phone', install_id: vault.get('cp_connect_install_id_v1') } });
    expect(tickets(calls)).toEqual([]);
  });

  it('reutiliza o aparelho guardado e, liberado, o que falta entra sozinho, menos o que a pessoa tirou', async () => {
    saveDevice();
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    const pc2: ConnectMachine = { machine_id: 'pc2', name: 'pc2', host: 'pc2.acme.hangar.dev.br', online: true };
    const approved = { status: 'approved', token: 'device-a' };
    const calls = network({ device: 'approved', statuses: [approved, approved, approved],
      route: (call) => {
        if (call.url.pathname === '/v1/machines') return json([online, pc2]);
        const id = /^\/v1\/machines\/(\w+)\/devices$/.exec(call.url.pathname)?.[1];
        if (id) return json({ url: `https://${id}.acme.hangar.dev.br`, ticket: '{"nonce":"n"}', signature: 'c2ln' });
        const isPc2 = call.url.host === 'pc2.acme.hangar.dev.br' && !call.url.pathname.startsWith('/api/connect');
        return isPc2 ? json({ identificador: 'pc2', lan_url: '' }) : undefined;
      } });
    const inApp = () => servers().map((server) => server.id).sort();

    await open();
    await elapse(6000);
    expect(inApp()).toEqual(['pc1', 'pc2']);
    expect(registers(calls)).toEqual([]);
    expect(tickets(calls).map((call) => call.device)).toEqual(['ad1:ad-secret', 'ad1:ad-secret']);

    // Tirado, não volta: nem relendo a conta, nem saindo e entrando nela.
    connect().removeFromApp(online);
    await connect().refreshMachines();
    await elapse(6000);
    await connect().signOut();
    await open();
    await elapse(6000);
    expect(inApp()).toEqual(['pc2']);
    expect(tickets(calls)).toHaveLength(2);

    // Adicionar desfaz.
    const entering = connect().enter(online);
    await elapse(6000);
    await entering;
    expect(inApp()).toEqual(['pc1', 'pc2']);
  });

  it('o computador que recusou a credencial entra de novo sozinho, sem repetir em seguida', async () => {
    saveDevice();
    await seed([{ ...entry, token: 'dead-token', disabled: true }]);
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    const approved = { status: 'approved', token: 'device-b' };
    const calls = network({ device: 'approved', statuses: [approved, approved] });
    await open();
    await elapse(6000);
    expect(servers()).toHaveLength(1);
    expect(servers()[0]).toMatchObject({ id: 'pc1', token: 'device-b', disabled: false });
    expect(tickets(calls)).toHaveLength(1);

    // Recusada de novo logo depois: espera, em vez de pedir outra a cada leitura.
    useServers.getState().markInvalid('pc1', 'device-b');
    expect(servers()[0].disabled).toBe(true);
    await connect().refreshMachines();
    await elapse(60_000, 5000);
    expect(tickets(calls)).toHaveLength(1);
    await elapse(10 * 60_000, 30_000);
    await elapse(6000);
    expect(tickets(calls)).toHaveLength(2);
    expect(servers()[0].disabled).toBe(false);
  });

  it('servidor removido na tela de Máquinas não volta na próxima leitura', async () => {
    saveDevice();
    await seed([entry]);
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    network({ device: 'approved', statuses: [{ status: 'approved', token: 'device-a' }] });
    await open();
    await elapse(1000);
    connect().forgetServer(servers()[0]);
    await connect().refreshMachines();
    await elapse(6000);
    expect(servers()).toEqual([]);
  });

  it('falha de rede tenta de novo em 1, 5 e 15 minutos, um pedido por vez', async () => {
    saveDevice();
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    const calls = network({ device: 'approved', route: (call) => (tickets([call]).length ? json({}, 503) : undefined) });
    await open();
    await elapse(5000);
    expect(tickets(calls)).toHaveLength(1);
    // Reler a conta no meio da espera não adianta a tentativa.
    await connect().refreshMachines();
    await elapse(40_000, 5000);
    expect(tickets(calls)).toHaveLength(1);
    await elapse(30_000, 5000);
    expect(tickets(calls)).toHaveLength(2);
    await elapse(4 * 60_000, 10_000);
    expect(tickets(calls)).toHaveLength(2);
    await elapse(2 * 60_000, 10_000);
    expect(tickets(calls)).toHaveLength(3);
    await elapse(10 * 60_000, 30_000);
    expect(tickets(calls)).toHaveLength(3);
    await elapse(8 * 60_000, 30_000);
    expect(tickets(calls)).toHaveLength(4);
    await connect().signOut();
  });

  it.each([['limite de pedidos', 429], ['recusa', 403]])('%s não tenta de novo sozinho', async (_case, status) => {
    saveDevice();
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    const calls = network({ device: 'approved', route: (call) => (tickets([call]).length ? json({}, status) : undefined) });
    await open();
    await elapse(20 * 60_000, 60_000);
    await connect().refreshMachines();
    await elapse(5000);
    expect(tickets(calls)).toHaveLength(1);
    expect(connect().entries.pc1.phase).toBe('failed');
  });

  it('desligado entra quando liga', async () => {
    saveDevice();
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    let on = false;
    const calls = network({ device: 'approved', statuses: [{ status: 'approved', token: 'device-a' }],
      route: (call) => (call.url.pathname === '/v1/machines' ? json([on ? online : offline]) : undefined) });
    await open();
    await elapse(5000);
    expect(tickets(calls)).toEqual([]);
    on = true;
    await connect().syncAccount();
    await elapse(6000);
    expect(servers().map((server) => server.id)).toEqual(['pc1']);
  });

  it('entrada pelo código registra de novo o aparelho guardado que ainda esperava, e ele entra liberado', async () => {
    saveDevice();
    const calls = network({ device: 'pending', machines: [], route: (call) => {
      if (call.url.pathname === '/v1/login/email/confirm') return json({ token: 'proven-token', name: 'acme', created: false });
      return registers([call]).length ? json({ device_id: 'ad9', device_secret: 'ad9-secret', status: 'approved' }, 201) : undefined;
    } });
    await connect().confirmLoginCode('req1', ' Ana@Example.com ', '123456');
    expect(calls.find((call) => call.url.pathname === '/v1/login/email/confirm')?.body)
      .toEqual({ request_id: 'req1', email: 'ana@example.com', code: '123456' });
    expect(registers(calls)).toHaveLength(1);
    expect(connect()).toMatchObject({ device: { id: 'ad9', status: 'approved' }, entered: { created: false }, email: { email: 'ana@example.com' } });
  });

  it('entrar com outra caixa no nome usa a conta em minúsculas e reaproveita o aparelho guardado', async () => {
    vault.set(DEVICE_KEY, JSON.stringify({ name: 'Acme', serviceUrl: CONNECT_SERVICE_URL, id: 'ad1', secret: 'ad-secret' }));
    const calls = network({ device: 'approved', machines: [], route: accountLookup });
    await connect().signInAnywhere(' ACME ', 'long-password');
    await settle();

    expect(calls.find((call) => call.url.pathname === '/v1/sessions' && call.method === 'POST')?.body?.name).toBe('acme');
    expect(connect().account?.name).toBe('acme');
    expect(JSON.parse(vault.get(ACCOUNT_KEY)!).name).toBe('acme');
    expect(connect().device).toEqual({ id: 'ad1', secret: 'ad-secret', status: 'approved' });
    expect(registers(calls)).toEqual([]);
  });

  it('conta guardada com maiúsculas abre em minúsculas e acha o aparelho', async () => {
    vault.set(ACCOUNT_KEY, JSON.stringify({ serviceUrl: CONNECT_SERVICE_URL, token: 'account-token', name: 'Acme' }));
    saveDevice();
    const calls = network({ device: 'approved', machines: [] });
    await connect().load();
    expect(connect().account?.name).toBe('acme');
    await connect().refreshDevices();
    expect(connect().device?.id).toBe('ad1');
    expect(registers(calls)).toEqual([]);
  });

  it('pendente com entrada aprovada numa máquina pede a ela que o libere na conta (migração)', async () => {
    await seed([entry]);
    saveDevice();
    let status = 'pending';
    const calls = network({ route: (call) => {
      if (call.url.pathname === '/v1/devices/ad1' && call.method === 'GET') return json({ status });
      if (vouches([call]).length) { status = 'approved'; return json({ status: 'approved' }); }
      return undefined;
    } });

    await open();

    expect(connect().device?.status).toBe('approved');
    expect(vouches(calls)).toHaveLength(1);
    expect(vouches(calls)[0]).toMatchObject({ method: 'POST', auth: 'Bearer device-token', body: { device_id: 'ad1', device_secret: 'ad-secret' } });
    expect(vouches(calls)[0].url.origin).toBe(MACHINE_URL);
  });

  it('máquina que não libera deixa o aparelho pendente, e não é perguntada de novo', async () => {
    await seed([entry]);
    saveDevice();
    const calls = network({ route: (call) => (vouches([call]).length ? json({}, 404) : undefined) });

    await open();
    await connect().refreshDevices();

    expect(connect().device?.status).toBe('pending');
    expect(connect().deviceError).toBe('');
    expect(vouches(calls)).toHaveLength(1);
  });

  it('pedido vencido registra outro; revogado fica revogado até provar o e-mail de novo', async () => {
    saveDevice();
    const newId = (call: Call) => (registers([call]).length ? json({ device_id: 'ad9', device_secret: 'ad9-secret', status: 'pending' }, 201) : undefined);
    network({ route: (call) => newId(call) ?? (call.url.pathname === '/v1/devices/ad1' ? json({}, 404) : undefined) });
    await open();
    expect(connect().device).toEqual({ id: 'ad9', secret: 'ad9-secret', status: 'pending' });
    expect(JSON.parse(vault.get(DEVICE_KEY)!)).toMatchObject({ id: 'ad9', secret: 'ad9-secret' });

    await connect().signOut();
    saveDevice();
    const calls = network({ device: 'revoked', machines: [], route: (call) => {
      if (call.url.pathname === '/v1/login/email/confirm') return json({ token: 'proven-token', name: 'acme', created: false });
      return registers([call]).length ? json({ device_id: 'ad10', device_secret: 'ad10-secret', status: 'approved' }, 201) : undefined;
    } });
    await open();
    expect(connect().device?.status).toBe('revoked');
    expect(registers(calls)).toEqual([]);

    await connect().signOut();
    expect(vault.has(DEVICE_KEY)).toBe(false);
    await connect().confirmLoginCode('req1', 'ana@example.com', '123456');
    expect(connect().device).toEqual({ id: 'ad10', secret: 'ad10-secret', status: 'approved' });
  });

  it('cofre ilegível não registra outro aparelho por cima do guardado', async () => {
    saveDevice();
    broken.read.add(DEVICE_KEY);
    const calls = network();
    await open();
    expect(connect().device).toBeNull();
    expect(connect().deviceError).toBe(m.connect_error_vault());
    expect(registers(calls)).toEqual([]);
  });

  it('sessão vencida na consulta do aparelho volta ao login', async () => {
    saveDevice();
    network({ route: (call) => (call.url.pathname === '/v1/devices/ad1' ? json({}, 401) : undefined) });
    await open();
    expect(connect().account).toBeNull();
    expect(connect().notice).toBe(m.connect_session_ended());
  });

  it('liberado, lista os aparelhos da conta e libera, recusa ou tira acesso pelo serviço', async () => {
    saveDevice();
    const rows = [{ device_id: 'ad1', name: 'fixture-phone', status: 'approved', created_at: 1, approved_at: 2, revoked_at: null },
      { device_id: 'ad2', name: 'Pixel', status: 'pending', created_at: 3, approved_at: null, revoked_at: null }];
    const calls = network({ device: 'approved', rows, machines: [] });
    await open();
    expect(connect().devices).toEqual({ rows, error: '' });

    await connect().answerDevice('ad2', true);
    await connect().answerDevice('ad3', false);

    expect(calls.filter((call) => /^\/v1\/devices\/ad[23]/.test(call.url.pathname)).map((call) => `${call.method} ${call.url.pathname} ${call.device}`))
      .toEqual(['POST /v1/devices/ad2/approve ad1:ad-secret', 'DELETE /v1/devices/ad3 ad1:ad-secret']);
  });

  it('mantém a lista na tela quando a leitura falha', async () => {
    saveDevice();
    const rows = [{ device_id: 'ad1', name: 'fixture-phone', status: 'approved', created_at: 1, approved_at: 2, revoked_at: null }];
    network({ device: 'approved', rows, machines: [] });
    await open();
    network({ device: 'approved', machines: [], route: (call) => (call.url.pathname === '/v1/devices' ? json({}, 500) : undefined) });

    await connect().refreshDevices();

    expect(connect().devices.rows).toEqual(rows);
    expect(connect().devices.error).toBe(m.connect_error_unavailable());
  });

  it('bilhete recusado porque o aparelho perdeu o acesso marca o aparelho e diz o motivo', async () => {
    saveDevice();
    network({ device: 'approved', machines: [],
      route: (call) => (tickets([call]).length ? json({ error: 'fixture', reason: 'device_revoked' }, 403) : undefined) });
    await open();

    expect(await connect().enter(online)).toBeNull();

    expect(connect().entries.pc1).toEqual({ phase: 'failed', error: m.connect_error_device_revoked() });
    expect(connect().device?.status).toBe('revoked');
  });

});

describe('retorno do Google', () => {
  const finishes = (calls: Call[]) => calls.filter((call) => call.url.pathname === '/v1/login/google/finish');
  const google = (answer = json({ token: 'google-token', name: 'k3x9', created: true })) =>
    network({ machines: [], route: ({ url }) => (url.pathname === '/v1/login/google/finish' ? answer : undefined) });

  it('sem pedido aberto neste aparelho é ignorado', async () => {
    const calls = google();
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('ignored');
    expect(calls).toEqual([]);
    expect(connect().account).toBeNull();
  });

  it('troca o código uma vez só, com o segredo guardado, e abre a conta', async () => {
    const calls = google();
    await savePendingGoogle({ verifier: 'fixture-verifier' });
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('done');
    expect(connect()).toMatchObject({ account: { token: 'google-token', name: 'k3x9' }, entered: { created: true }, googleWaiting: false });
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('ignored');
    expect(finishes(calls).map((call) => call.body)).toEqual([{ code: 'fixture-code', verifier: 'fixture-verifier' }]);
  });

  it('sair enquanto o Google responde não reabre a conta', async () => {
    network({ machines: [], route: ({ url }) => {
      if (url.pathname !== '/v1/login/google/finish') return undefined;
      void connect().signOut();
      return json({ token: 'google-token', name: 'k3x9', created: false });
    } });
    await savePendingGoogle({ verifier: 'fixture-verifier' });
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('ignored');
    expect(connect().account).toBeNull();
    expect(vault.has(ACCOUNT_KEY)).toBe(false);
  });

  it('desistência no navegador diz o motivo e gasta o pedido', async () => {
    const calls = google();
    await savePendingGoogle({ verifier: 'fixture-verifier' });
    await expect(connect().finishGoogle({ error: 'google_cancelled' })).rejects.toThrow(m.login_google_cancelled());
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('ignored');
    expect(finishes(calls)).toEqual([]);
  });
});

describe('vínculo com o Google', () => {
  const linked = { require_approval: false, has_password: true, google_available: true, google: { email: 'ana.lima@example.com', removable: true },
    apple_available: false, apple: null };
  const unlinked = { ...linked, google: null };
  const finishes = (calls: Call[]) => calls.filter((call) => call.url.pathname === '/v1/accounts/google/finish');
  const service = (finish: (call: Call) => Response = () => json(linked)) => network({ machines: [], device: 'approved', route: (call) => {
    if (call.url.pathname === '/v1/accounts/google/finish') return finish(call);
    if (call.url.pathname === '/v1/accounts/google') {
      return call.method === 'DELETE' ? json(unlinked) : json({ url: 'https://accounts.google.com/o/oauth2/v2/auth?state=s' });
    }
    return undefined;
  } });
  const pendingLink = (link = 'acme') => savePendingGoogle({ verifier: 'fixture-verifier', link });
  afterEach(() => { vi.restoreAllMocks(); });

  it('abre o navegador, guarda de qual conta é e o retorno traz os ajustes com o Google', async () => {
    const browser = vi.spyOn(Linking, 'openURL');
    const calls = service();
    await open();
    await connect().linkGoogle();
    expect(browser).toHaveBeenCalledWith('https://accounts.google.com/o/oauth2/v2/auth?state=s');
    expect(connect().googleWaiting).toBe(true);

    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('done');
    expect(connect()).toMatchObject({ account: { name: 'acme', token: 'account-token' }, settings: linked, googleWaiting: false, googleTaken: '', entered: null });
    expect(finishes(calls)).toMatchObject([{ auth: 'Bearer account-token', device: 'ad1:ad-secret', body: { code: 'fixture-code' } }]);
    expect(calls.some((call) => call.url.pathname === '/v1/login/google/finish')).toBe(false);
  });

  it('Google de outra conta com computadores: guarda o e-mail dele e os ajustes ficam como estavam', async () => {
    service(() => json({ taken: 'ana.antiga@example.com' }));
    await open();
    useConnect.setState({ settings: unlinked });
    await pendingLink();
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('done');
    expect(connect()).toMatchObject({ settings: unlinked, googleTaken: 'ana.antiga@example.com' });
  });

  it('retorno com o app aberto por ele leva a credencial do aparelho', async () => {
    const calls = service();
    vault.set(ACCOUNT_KEY, JSON.stringify({ serviceUrl: CONNECT_SERVICE_URL, token: 'account-token', name: 'acme' }));
    await pendingLink();
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('done');
    expect(finishes(calls).map((call) => call.device)).toEqual(['ad1:ad-secret']);
  });

  it.each([['com outra conta aberta', true], ['sem conta', false]])('retorno do vínculo %s falha e não entra em nada', async (_case, other) => {
    const calls = service();
    if (other) await open('other', 'other-token');
    await pendingLink();
    await expect(connect().finishGoogle({ code: 'fixture-code' })).rejects.toThrow(m.connect_google_failed());
    expect(connect().account?.name).toBe(other ? 'other' : undefined);
    expect(connect().settings).toBeNull();
    expect(finishes(calls)).toEqual([]);
  });

  it('conta trocada enquanto o serviço responde não recebe o vínculo da outra', async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    service();
    await open();
    const answer = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (new URL(String(input)).pathname === '/v1/accounts/google/finish') await gate;
      return answer(input, init);
    });
    await pendingLink();
    const finishing = connect().finishGoogle({ code: 'fixture-code' });
    await vi.waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([input]) => String(input).endsWith('/v1/accounts/google/finish'))).toBe(true));
    await open('other', 'other-token');
    release();
    expect(await finishing).toBe('ignored');
    expect(connect()).toMatchObject({ account: { name: 'other' }, settings: null, googleTaken: '' });
  });

  it('conta trocada enquanto o vínculo começa não abre o navegador', async () => {
    const browser = vi.spyOn(Linking, 'openURL');
    service();
    await open();
    const linking = connect().linkGoogle();
    await open('other', 'other-token');
    await linking;
    expect(browser).not.toHaveBeenCalled();
    expect(connect().googleWaiting).toBe(false);
  });

  it.each([
    ['google_cancelled', () => m.connect_google_cancelled()],
    ['google_email_unproven', () => m.connect_google_failed()],
  ])('retorno %s diz o motivo e gasta o pedido', async (error, message) => {
    const calls = service();
    await open();
    await pendingLink();
    await expect(connect().finishGoogle({ error })).rejects.toThrow(message());
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('ignored');
    expect(finishes(calls)).toEqual([]);
  });

  it('Desvincular atualiza os ajustes com a resposta', async () => {
    const calls = service();
    await open();
    useConnect.setState({ settings: linked });
    await connect().unlinkGoogle();
    expect(connect().settings).toEqual(unlinked);
    expect(calls.filter((call) => call.method === 'DELETE').map((call) => [call.url.pathname, call.device])).toEqual([['/v1/accounts/google', 'ad1:ad-secret']]);
  });
});

describe('entrada no iPhone', () => {
  const GOOGLE_URL = 'https://accounts.google.com/o/oauth2/v2/auth?state=s';
  const credential = { identityToken: 'id-token', authorizationCode: 'auth-code', email: 'ana@example.com' };
  const cancelled = () => Object.assign(new Error('fixture-cancel'), { code: 'ERR_REQUEST_CANCELED' });
  const settings = { require_approval: false, has_password: true, google_available: true, google: null, apple_available: true, apple: null };
  const linked = { ...settings, apple: { email: 'ana@example.com', removable: true } };
  const os = Platform.OS;
  let events: { evento?: string; codigo?: string }[] = [];
  const service = (route: (call: Call) => Response | undefined = () => undefined) => network({ machines: [], device: 'approved', route: (call) => {
    const custom = route(call);
    if (custom) return custom;
    const { pathname } = call.url;
    if (pathname === '/v1/login/google') return json({ url: GOOGLE_URL });
    if (pathname.endsWith('/login/apple') || pathname.endsWith('/deletion-apple') || (pathname === '/v1/accounts/apple' && call.method === 'POST')) return json({ nonce: 'n1' });
    if (pathname.endsWith('/login/apple/finish') || pathname.endsWith('/login/google/finish')) return json({ token: 'new-token', name: 'k3x9', created: true });
    if (pathname === '/v1/accounts/apple/finish') return json(linked);
    if (pathname === '/v1/accounts/apple' || pathname === '/v1/accounts/settings') return json(settings);
    return undefined;
  } });
  const paths = (calls: Call[]) => calls.map((call) => `${call.method} ${call.url.pathname}`);
  beforeEach(() => {
    (Platform as { OS: string }).OS = 'ios';
    ios.modules = { ExponentConstants: { manifest: { ios: { usesAppleSignIn: true } } }, ExpoAppleAuthentication: {}, ExpoWebBrowser: {} };
    ios.signIn.mockReset().mockResolvedValue(credential);
    ios.session.mockReset();
    events = [];
    configureDiag({ registrar: (event) => { events.push(event); }, novoReq: () => '' });
  });
  afterEach(() => { (Platform as { OS: string }).OS = os; });

  it('a Apple recebe o nonce do serviço, e a prova dela abre a conta', async () => {
    const calls = service();
    expect(await connect().signInApple()).toEqual({ kind: 'done' });
    expect(ios.signIn).toHaveBeenCalledWith({ nonce: 'n1', requestedScopes: [1] });
    expect(calls.find((call) => call.url.pathname === '/v1/login/apple/finish')?.body).toEqual({ identity_token: 'id-token', authorization_code: 'auth-code' });
    expect(connect()).toMatchObject({ account: { token: 'new-token', name: 'k3x9' }, entered: { created: true } });
    expect(paths(calls)).toContain('POST /v1/devices');
  });

  it('fechar a folha da Apple volta em silêncio', async () => {
    const calls = service();
    ios.signIn.mockRejectedValue(cancelled());
    expect(await connect().signInApple()).toEqual({ kind: 'cancelled' });
    expect(connect().account).toBeNull();
    expect(paths(calls)).toEqual(['POST /v1/login/apple']);
    expect(events).toEqual([]);
  });

  it('e-mail que já tem conta volta com ele, sem entrar', async () => {
    service(({ url }) => (url.pathname === '/v1/login/apple/finish' ? json({ error: 'x', reason: 'apple_email_has_account' }, 409) : undefined));
    expect(await connect().signInApple()).toEqual({ kind: 'taken', email: 'ana@example.com' });
    ios.signIn.mockResolvedValue({ ...credential, email: null });
    expect(await connect().signInApple()).toEqual({ kind: 'taken', email: '' });
    expect(connect().account).toBeNull();
  });

  it.each([
    ['serviço sem a chave', '/v1/login/apple', 503, 'apple_unavailable', () => m.connect_error_apple_unavailable()],
    ['serviço anterior à entrada', '/v1/login/apple', 404, null, () => m.connect_error_apple_unavailable()],
    ['prova recusada', '/v1/login/apple/finish', 401, null, () => m.login_apple_failed()],
  ])('%s diz o motivo e vai ao diário', async (_case, path, status, reason, message) => {
    service(({ url }) => (url.pathname === path ? json({ error: 'x', reason }, status) : undefined));
    await expect(connect().signInApple()).rejects.toThrow(message());
    expect(events).toMatchObject([{ evento: 'connect.apple_failed', codigo: String(status) }]);
  });

  it('sessão encerrada com a folha da Apple aberta sai da conta em vez de culpar a Apple', async () => {
    service(({ url, method }) => (url.pathname === '/v1/accounts' && method === 'DELETE' ? json({ error: 'x', reason: null }, 401) : undefined));
    await open();
    expect(await connect().deleteAccountWithApple()).toBe('session_ended');
    expect(connect()).toMatchObject({ account: null, notice: m.connect_session_ended() });
    expect(events).toEqual([]);
  });

  it('conta que só a Apple abre cadastra o e-mail com a prova dela, e fechar a folha não pede código', async () => {
    let taken = false;
    const calls = service(({ url, method }) => (url.pathname === '/v1/accounts/email-apple' ? json({ nonce: 'n1' })
      : url.pathname !== '/v1/accounts/email' ? undefined
        : method === 'GET' ? json({ email: null, pending: null }) : taken ? json({ error: 'x', reason: 'email_taken' }, 409) : new Response(null, { status: 202 })));
    await open();
    ios.signIn.mockRejectedValueOnce(cancelled());
    expect(await connect().addEmailWithApple('ana@example.com')).toBe(false);
    expect(calls.some((call) => call.method === 'PUT')).toBe(false);
    expect(await connect().addEmailWithApple('ana@example.com')).toBe(true);
    expect(calls.filter((call) => call.method === 'PUT').map((call) => [call.url.pathname, call.device, call.body])).toEqual([
      ['/v1/accounts/email', 'ad1:ad-secret', { name: 'acme', email: 'ana@example.com', apple: { identity_token: 'id-token', authorization_code: 'auth-code' } }],
    ]);
    taken = true;
    await expect(connect().addEmailWithApple('ana@example.com')).rejects.toThrow(m.connect_email_taken());
  });

  it('sessão encerrada ao cadastrar o e-mail pela Apple sai da conta', async () => {
    service(({ url }) => (url.pathname === '/v1/accounts/email-apple' ? json({ error: 'x', reason: null }, 401) : undefined));
    await open();
    await expect(connect().addEmailWithApple('ana@example.com')).rejects.toThrow(m.connect_session_ended());
    expect(connect()).toMatchObject({ account: null, notice: m.connect_session_ended() });
    expect(events).toEqual([]);
  });

  it('recusa do próprio iPhone não vira erro de rede', async () => {
    service();
    ios.signIn.mockRejectedValue(Object.assign(new Error('fixture'), { code: 'ERR_REQUEST_UNKNOWN' }));
    await expect(connect().signInApple()).rejects.toThrow(m.login_apple_failed());
    expect(events).toMatchObject([{ evento: 'connect.apple_failed', codigo: 'err_request_unknown' }]);
  });

  it('o Google abre por cima do app, e o retorno abre a conta sem passar pela rota', async () => {
    const browser = vi.spyOn(Linking, 'openURL');
    ios.session.mockResolvedValue({ type: 'success', url: 'hangar://connect-login?code=fixture-code' });
    const calls = service();
    expect(await connect().startGoogle()).toBe(true);
    expect(ios.session).toHaveBeenCalledWith(GOOGLE_URL, 'hangar://connect-login');
    expect(browser).not.toHaveBeenCalled();
    expect(calls.find((call) => call.url.pathname === '/v1/login/google/finish')?.body).toMatchObject({ code: 'fixture-code' });
    expect(connect()).toMatchObject({ account: { token: 'new-token' }, googleWaiting: false });
    browser.mockRestore();
  });

  it.each([
    ['fechar a janela', { type: 'cancel' }],
    ['recusar no Google', { type: 'success', url: 'hangar://connect-login?error=google_cancelled' }],
  ])('%s não é erro e gasta o pedido', async (_case, result) => {
    ios.session.mockResolvedValue(result);
    service();
    expect(await connect().startGoogle()).toBe(true);
    expect(connect()).toMatchObject({ account: null, googleWaiting: false });
    expect(await connect().finishGoogle({ code: 'fixture-code' })).toBe('ignored');
    expect(events).toEqual([]);
  });

  it('janela do Google que não abre diz que falhou e vai ao diário', async () => {
    ios.session.mockRejectedValue(new Error('fixture'));
    service();
    await expect(connect().startGoogle()).rejects.toThrow(m.login_google_failed());
    expect(events).toMatchObject([{ evento: 'connect.google_failed', codigo: 'connect_google_session_failed' }]);
  });

  it('vincula a Apple com a credencial do aparelho, e desvincular atualiza os ajustes', async () => {
    const calls = service();
    await open();
    await connect().linkApple();
    expect(connect()).toMatchObject({ settings: linked, appleTaken: '', entered: null });
    await connect().unlinkApple();
    expect(connect().settings?.apple).toBeNull();
    expect(calls.filter((call) => call.url.pathname.startsWith('/v1/accounts/apple')).map((call) => [call.method, call.device]))
      .toEqual([['POST', 'ad1:ad-secret'], ['POST', 'ad1:ad-secret'], ['DELETE', 'ad1:ad-secret']]);
  });

  it('Apple de outra conta guarda o e-mail dela, e fechar a folha não muda nada', async () => {
    service(({ url }) => (url.pathname === '/v1/accounts/apple/finish' ? json({ taken: 'bia@example.com' }) : undefined));
    await open();
    useConnect.setState({ settings });
    await connect().linkApple();
    expect(connect()).toMatchObject({ settings, appleTaken: 'bia@example.com' });
    ios.signIn.mockRejectedValue(cancelled());
    await connect().linkApple();
    expect(connect()).toMatchObject({ settings, appleTaken: '' });
  });

  it('exclusão pela Apple: fechar a folha mantém a conta, a recusa não derruba a sessão, e a prova aceita exclui', async () => {
    let refuse = true;
    const calls = service(({ url, method }) => (url.pathname === '/v1/accounts' && method === 'DELETE'
      ? refuse ? json({ error: 'x', reason: 'wrong_code' }, 401) : empty() : undefined));
    await open();
    ios.signIn.mockRejectedValueOnce(cancelled());
    expect(await connect().deleteAccountWithApple()).toBe('cancelled');
    await expect(connect().deleteAccountWithApple()).rejects.toThrow(m.connect_apple_failed());
    expect(connect().account?.name).toBe('acme');
    refuse = false;
    expect(await connect().deleteAccountWithApple()).toBe('deleted');
    expect(calls.filter((call) => call.url.pathname === '/v1/accounts').at(-1)?.body).toEqual({ apple: { identity_token: 'id-token', authorization_code: 'auth-code' } });
    expect(connect()).toMatchObject({ account: null, notice: m.connect_account_deleted() });
  });
});

describe('religar o Connect', () => {
  const reverted: Server = { id: 's1', label: 's1', baseUrl: 'https://pc1.tail.ts.net', token: 'owner-password', connectOff: true };
  const reach = (connectUrl: string | null) => ({ url, method }: Call) => {
    if (url.pathname === '/api/alcance') return json({ connect: connectUrl });
    if (url.pathname === '/api/connect/devices/self' && method === 'POST') return json({ device_id: 'dev2', token: 'device-token' });
    return undefined;
  };

  it('tira a marca e a promoção volta a rodar', async () => {
    await seed([reverted]);
    network({ route: reach(MACHINE_URL) });

    expect(await connect().turnOnConnect(servers()[0])).toBe(true);

    expect(servers()[0]).toMatchObject({ token: 'device-token', credential: 'device', deviceId: 'dev2', ownerToken: 'owner-password' });
    expect(servers()[0].connectOff).toBeUndefined();
  });

  it('sem Connect na máquina tira a marca e mantém a senha', async () => {
    await seed([reverted]);
    network({ route: reach(null) });

    expect(await connect().turnOnConnect(servers()[0])).toBe(false);

    expect(servers()[0].token).toBe('owner-password');
    expect(servers()[0].connectOff).toBeUndefined();
  });
});

describe('listas e legendas da tela', () => {
  // Meio do dia local: "hoje" não vira em nenhum fuso.
  const NOW = new Date(2026, 10, 7, 12).getTime() / 1000;
  const device = (id: string, extra: Partial<AccountDevice> = {}): AccountDevice =>
    ({ device_id: id, name: id, status: 'approved', created_at: NOW - 86_400, approved_at: NOW - 3_600, revoked_at: null, ...extra });
  beforeEach(() => { vi.useFakeTimers({ toFake: ['Date'] }); vi.setSystemTime(new Date(NOW * 1000)); });

  it('tempo desde: agora há pouco, minutos, horas, ontem e dias', () => {
    expect([30, 300, 7_200, 90_000, 6 * 86_400].map((ago) => since(NOW - ago))).toEqual([m.connect_ago_now(), m.connect_ago_min({ n: 5 }),
      m.connect_ago_hours({ n: 2 }), m.connect_ago_yesterday(), m.connect_ago_days({ n: 6 })]);
  });

  it('computador da conta fica fora de Celulares e o pedido dele entra em Pedidos; este aparelho e os de teste à parte', () => {
    const rows = [device('self'), device('moto'), device('pixel', { last_used: NOW - 60 }), device('pc', { kind: 'machine' }), device('pc-new', { kind: 'machine', status: 'pending' }),
      device('emu1', { test: true }), device('emu2', { test: true }), device('old', { status: 'revoked' }), device('self-pending', { status: 'pending' })];
    const phones = accountPhones(rows, 'self');
    expect(phones.self?.device_id).toBe('self');
    // O usado por último primeiro; sem uso, no fim.
    expect(phones.phones.map((row) => row.device_id)).toEqual(['pixel', 'moto']);
    expect(phones.tests.map((row) => row.device_id)).toEqual(['emu1', 'emu2']);
    expect(phones.total).toBe(5);
    expect(accessRequests(rows, 'self-pending').map((row) => row.device_id)).toEqual(['pc-new']);
    expect(accountPhones(null).total).toBe(0);
  });

  it('a legenda leva cidade, uso e liberação, e campo ausente some sem deixar separador', () => {
    expect(deviceLegend(device('a', { city: 'Uberlândia, MG', last_used: NOW - 300 }))).toEqual([{ city: 'Uberlândia, MG' },
      { text: m.connect_used({ when: m.connect_ago_min({ n: 5 }) }) }, { text: m.connect_released_today() }]);
    // Serviço antigo: sem cidade nem uso.
    expect(legendText(deviceLegend(device('b')))).toBe(m.connect_released_today());
    expect(deviceLegend(device('c', { approved_at: null, city: null, last_used: null }))).toEqual([]);
    expect(legendText(requestLegend(device('d', { created_at: NOW - 10, install_code: 'AB12-CD34', city: 'São Paulo, SP' }))))
      .toBe(`São Paulo, SP · ${m.connect_ago_now()} · ${m.connect_request_code({ code: 'AB12-CD34' })}`);
    expect(legendText(requestLegend(device('e', { created_at: NOW - 10 })))).toBe(m.connect_ago_now());
  });

  it('os de teste numa linha: nome, cidade e uso do mais recente, liberados na data do último', () => {
    const group = testGroup([device('emu1', { last_used: NOW - 600, city: 'Recife, PE', approved_at: NOW - 3 * 86_400 }),
      device('emu2', { last_used: NOW - 60, city: 'Uberlândia, MG', approved_at: NOW - 2 * 86_400 })]);
    expect(group.name).toBe('emu2');
    const date = new Date((NOW - 2 * 86_400) * 1000).toLocaleDateString(intlLocale(), { day: '2-digit', month: '2-digit' });
    expect(legendText(group.legend)).toBe(`Uberlândia, MG · ${m.connect_used({ when: m.connect_ago_min({ n: 1 }) })} · ${m.connect_released_many_on({ date })}`);
  });

  it('avisa de quem entrou sozinho depois deste aparelho, um por login, preferindo o computador', () => {
    const later = (id: string, extra: Partial<AccountDevice> = {}) => device(id, { self_approved: true, created_at: NOW - 60, ...extra });
    const rows = [device('self', { login: 'me', created_at: NOW - 3_600 }), later('my-pc', { login: 'me', kind: 'machine' }),
      later('app', { login: 'other' }), later('pc', { login: 'other', kind: 'machine' }), later('alone'),
      later('before', { login: 'old', created_at: NOW - 7_200 }), later('released', { login: 'asked', self_approved: false }),
      later('gone', { login: 'out', status: 'revoked' }), later('read', { login: 'read' })];
    const keys = (selfId?: string) => newDeviceNotices(rows, selfId, (key) => key === 'read').map(({ key, row }) => [key, row.device_id]);
    expect(keys('self')).toEqual([['other', 'pc'], ['alone', 'alone']]);
    // Sem este aparelho na lista não há "depois dele".
    expect(keys(undefined)).toEqual([]);
  });

  it('situação do computador: a credencial que ele recusou aparece como recusada e conta como faltando', () => {
    const base = { access: 'ok', removed: false } as const;
    expect(machineStatus(online, { ...base, server: entry }).kind).toBe('in');
    expect(machineStatus(online, { ...base, server: { ...entry, disabled: true } })).toEqual({ kind: 'refused', error: m.connect_refused_help() });
    expect(machineStatus(online, base).kind).toBe('adding');
    expect(machineStatus(offline, base).kind).toBe('off');
    expect(machineStatus(offline, { ...base, removed: true }).kind).toBe('removed');
    expect(machineStatus(online, { ...base, access: 'blocked' }).kind).toBe('waiting');
    // O computador é que espera a liberação: nada é pedido a ele até lá.
    expect(machineStatus({ ...online, device_status: 'pending' }, base).kind).toBe('waiting');
    expect(missingMachines([{ ...online, device_status: 'pending' }, { ...online, device_status: 'approved' }], [])).toHaveLength(1);
    expect(missingMachines([online], [entry])).toEqual([]);
    expect(missingMachines([online], [{ ...entry, disabled: true }])).toEqual([online]);
    // De volta à senha guardada depois da recusa: a credencial da conta também se refaz.
    expect(missingMachines([online], [{ ...entry, credential: undefined, connectOff: true }])).toEqual([online]);
  });

  it('computador: no ar com a cidade, desligado com quando e onde foi visto', () => {
    const pc: ConnectMachine = { machine_id: 'pc', name: 'pc', host: 'pc.acme.hangar.dev.br', online: true, city: 'Uberlândia, MG' };
    expect(machineLegend(pc)).toEqual([{ dot: 'on', text: m.connect_computer_online() }, { city: 'Uberlândia, MG' }]);
    expect(machineLegend({ ...pc, online: false, last_seen: NOW - 6 * 86_400, city: 'São Paulo, SP' })).toEqual([
      { dot: 'off', text: m.connect_computer_off() }, { text: m.connect_seen_in({ when: m.connect_ago_days({ n: 6 }) }), city: 'São Paulo, SP' }]);
    expect(machineLegend({ ...pc, online: false, last_seen: NOW - 86_400, city: null })[1]).toEqual({ text: m.connect_seen({ when: m.connect_ago_yesterday() }) });
    // Serviço antigo: só o estado.
    expect(machineLegend({ machine_id: 'x', name: 'x', host: 'x.acme.hangar.dev.br', online: false })).toEqual([{ dot: 'off', text: m.connect_computer_off() }]);
  });
});
