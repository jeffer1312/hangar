import { createHash, createHmac } from 'node:crypto';
import { describe, test, expect, vi, beforeEach, afterEach, onTestFinished } from 'vitest';
import { baseOf, configureApi, configureDiag, definirArmazem, _resetRotasForTests, estaDesligado, isServerParked, registrarFalha, registrarSucesso, retryAfterMs, retentarAgora } from '@hangar/core';
import { prefs } from './prefs';
import * as m from '@hangar/core/src/paraglide/messages';

const { memory } = vi.hoisted(() => ({ memory: new Map<string, string>() }));
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({
    getString: (key: string) => memory.get(key),
    set: (key: string, value: string) => { memory.set(key, value); },
    remove: (key: string) => { memory.delete(key); },
  }),
}));
import { useServers } from './servers';
import { useSessions, WARM_RESUME_COALESCE_MS, _resetSessionsForTests, configureBootSnapshotStorage, markLeavingPair, setPairNotice, setMachineDiscovery, setConnectAccount, connectAccountChanged } from './sessions';
import { BOOT_SNAPSHOT_KEY, saveBootSnapshot } from './bootSnapshot';
import { workReviewSummaries } from '../features/workReview/summaries';

const avisos: string[] = [];
const cooldownStorage = {
  getItem: (key: string) => prefs.getString(key) ?? null,
  setItem: (key: string, value: string) => prefs.set(key, value),
  removeItem: (key: string) => { prefs.remove(key); },
};

// mock SecureStore para useServers não quebrar se load for chamado
vi.mock('expo-secure-store', () => {
  const m = new Map<string, string>();
  return {
    getItemAsync: async (k: string) => m.get(k) ?? null,
    setItemAsync: async (k: string, v: string) => { m.set(k, v); },
    deleteItemAsync: async (k: string) => { m.delete(k); },
  };
});

// fábrica de EventSource falso injetada via configureApi
type FakeES = {
  url: string;
  opts: Record<string, unknown>;
  listeners: Record<string, ((e: { data: string }) => void)[]>;
  close: ReturnType<typeof vi.fn>;
  trigger: (type: string, data: string) => void;
  onerror: ((e: unknown) => void) | null;
};

let created: FakeES[] = [];
let fetchMock: ReturnType<typeof vi.fn>;

async function settle() {
  for (let i = 0; i < 30; i++) await Promise.resolve();
}

function response(data: unknown, status = 200): Response {
  return { ok: status >= 200 && status < 300, status, json: async () => data } as Response;
}

function fakeCreateEventSource(url: string, opts: { withCredentials: boolean; headers?: Record<string, string> }): FakeES & { addEventListener: any; close: any; onerror: any; onopen: any; readyState: number } {
  const fake: FakeES = {
    url,
    opts,
    listeners: {},
    close: vi.fn(),
    onerror: null,
    trigger(type, data) {
      (this.listeners[type] ?? []).forEach((fn) => fn({ data }));
    },
  };
  const wrapper = {
    get url() { return fake.url; },
    addEventListener(type: string, fn: (e: { data: string }) => void) {
      (fake.listeners[type] ??= []).push(fn);
    },
    close: fake.close,
    get onerror() { return fake.onerror; },
    set onerror(fn: ((e: unknown) => void) | null) { fake.onerror = fn; },
    get onopen() { return null; },
    set onopen(_: unknown) {},
    get readyState() { return 1; },
    trigger: fake.trigger.bind(fake),
    listeners: fake.listeners,
    opts: fake.opts,
  } as unknown as FakeES & { addEventListener: any; close: any; onerror: any; onopen: any; readyState: number };
  created.push(wrapper as unknown as FakeES);
  return wrapper as any;
}

beforeEach(() => {
  created = [];
  memory.clear();
  configureBootSnapshotStorage(prefs);
  _resetSessionsForTests();
  _resetRotasForTests();
  definirArmazem(cooldownStorage);
  fetchMock = vi.fn(async () => response([]));
  vi.stubGlobal('fetch', fetchMock);
  useServers.setState({ servers: [], activeId: null, ready: true, vaultReadable: true, aviso: null });
  configureApi({
    getBaseUrl: () => useServers.getState().active()?.baseUrl ?? '',
    getToken: () => useServers.getState().active()?.token ?? null,
    onUnauthorized: () => {},
    origin: null,
    createEventSource: fakeCreateEventSource as any,
  });
  // um servidor ativo
  const s = { id: 'srv1', label: 'srv1', baseUrl: 'http://localhost:8765', token: 'tok' };
  useServers.setState({ servers: [s], activeId: s.id, ready: true });
});

afterEach(() => {
  setMachineDiscovery(() => {});
  configureDiag({ registrar: () => {}, novoReq: () => '' });
  _resetSessionsForTests();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

test('token novo apaga o cofre do servidor; evento igual ao antigo volta a valer', async () => {
  const event = JSON.stringify({ state: 'open', requests: [{ id: 'r1', interaction_id: 'i1', kind: 'approve' }] });
  const release = useSessions.getState().retain();
  await settle();
  created[0].trigger('vault', event);
  expect(useSessions.getState().vault.srv1?.requests[0]?.id).toBe('r1');
  useServers.setState({ servers: [{ ...useServers.getState().servers[0], token: 'new-token' }] });
  expect(useSessions.getState().vault.srv1).toBeUndefined();
  await settle();
  created[0].trigger('vault', event);
  expect(useSessions.getState().vault.srv1).toBeUndefined();
  created.at(-1)!.trigger('vault', event);
  expect(useSessions.getState().vault.srv1?.requests[0]?.id).toBe('r1');
  release();
});

test('integrations_approvals: guarda aprovações por servidor, ignora repetido/torto e limpa em token novo ou release', async () => {
  const card = {
    id: 'ap1',
    interaction_id: 'ii1',
    origin: 'srv1::chat',
    integration_id: 'github',
    integration_name: 'GitHub',
    tool: 'create_issue',
    arguments_preview: '{"title":"Teste"}',
    reason: 'Criar issue',
    expires_at: 9999999,
  };
  const event = JSON.stringify({ requests: [card] });
  const release = useSessions.getState().retain();
  await settle();
  created[0].trigger('integrations_approvals', event);
  const firstRef = useSessions.getState().integrationApprovals.srv1;
  expect(firstRef?.requests).toEqual([card]);

  // Evento repetido ou torto preserva a mesma referência.
  created[0].trigger('integrations_approvals', event);
  expect(useSessions.getState().integrationApprovals.srv1).toBe(firstRef);
  created[0].trigger('integrations_approvals', '{invalid');
  expect(useSessions.getState().integrationApprovals.srv1).toBe(firstRef);

  // Token novo apaga aprovações antigas; evento da conexão antiga é ignorado e da nova volta a valer.
  useServers.setState({ servers: [{ ...useServers.getState().servers[0], token: 'new-token' }] });
  expect(useSessions.getState().integrationApprovals.srv1).toBeUndefined();
  await settle();
  created[0].trigger('integrations_approvals', event);
  expect(useSessions.getState().integrationApprovals.srv1).toBeUndefined();
  created.at(-1)!.trigger('integrations_approvals', event);
  expect(useSessions.getState().integrationApprovals.srv1?.requests[0]?.id).toBe('ap1');

  release();
  expect(useSessions.getState().integrationApprovals).toEqual({});
});

test('rascunhos de WhatsApp: evento guarda os pendentes, torto mantém o anterior e servidor removido apaga', async () => {
  const draft = { id: 'd1', origin: 'srv1::web', chat_number: '5511999990000', text: 'oi', expires_at: '2026-11-24T14:10:00Z', state: 'pending' };
  const release = useSessions.getState().retain();
  await settle();
  created[0].trigger('whatsapp_outbox', JSON.stringify({ drafts: [draft, { ...draft, id: 'd2', state: 'sent' }] }));
  expect(useSessions.getState().whatsappOutbox.srv1?.drafts.map((d) => d.id)).toEqual(['d1']);
  created[0].trigger('whatsapp_outbox', '{"drafts":');
  expect(useSessions.getState().whatsappOutbox.srv1?.drafts.map((d) => d.id)).toEqual(['d1']);
  created[0].trigger('whatsapp_outbox', '{"drafts":[]}');
  expect(useSessions.getState().whatsappOutbox.srv1?.drafts).toEqual([]);
  useServers.setState({ servers: [] });
  expect(useSessions.getState().whatsappOutbox.srv1).toBeUndefined();
  release();
});

test('descoberta espera lista válida e roda uma vez por conexão, inclusive após retomar', async () => {
  const discover = vi.fn();
  setMachineDiscovery(discover);
  const release = useSessions.getState().retain();
  await settle();
  expect(discover).not.toHaveBeenCalled();
  created[0].trigger('sessions', 'invalid');
  expect(discover).not.toHaveBeenCalled();
  created[0].trigger('sessions', '[]');
  created[0].trigger('sessions', '[]');
  expect(discover).toHaveBeenCalledExactlyOnceWith(useServers.getState().servers[0]);
  useSessions.getState().setForeground(false);
  created[0].trigger('sessions', '[]');
  expect(discover).toHaveBeenCalledTimes(1);
  useSessions.getState().setForeground(true);
  await settle();
  expect(discover).toHaveBeenCalledTimes(1);
  created.at(-1)!.trigger('sessions', '[]');
  expect(discover).toHaveBeenCalledTimes(2);
  release();
});

test('descobre Tailscale que ficou disponível depois da primeira lista sem reconectar o SSE', async () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  let available = false;
  const server = { ...useServers.getState().servers[0], lan: { url: 'http://192.168.1.4:8765', id: 'owner' } };
  useServers.setState({ servers: [server] });
  fetchMock.mockImplementation(async (url: string) => {
    const parsed = new URL(url);
    if (parsed.pathname === '/api/alcance') return response({ enderecos: available ? [{ tipo: 'tailscale', url: 'http://100.64.0.2:8765' }] : [] });
    if (parsed.pathname === '/api/peers/prova') {
      const challenge = parsed.searchParams.get('desafio');
      return response({ identificador: 'owner', prova: createHmac('sha256', server.token).update(`${challenge}|owner`).digest('hex') });
    }
    return response([]);
  });
  const release = useSessions.getState().retain();
  await settle();
  created[0].trigger('sessions', '[]');
  await settle();
  expect(useServers.getState().servers[0].remote).toBeUndefined();
  available = true;
  created[0].trigger('ping', '');
  await settle();
  expect(fetchMock.mock.calls.filter(([url]) => String(url).endsWith('/api/alcance'))).toHaveLength(1);
  vi.setSystemTime(Date.now() + 31_000);
  created[0].trigger('ping', '');
  await settle();
  expect(useServers.getState().servers[0].remote).toEqual({ url: 'http://100.64.0.2:8765', id: 'owner' });
  expect(created).toHaveLength(1);
  release();
});

describe('credencial de aparelho e rota do Connect', () => {
  const connectUrl = 'https://pc1.acme.hangar.dev.br';
  const remote = { url: 'https://home2.tail.ts.net', id: 'home' };
  const server = { id: 'srv1', label: 'srv1', baseUrl: 'https://home.tail.ts.net', token: 'owner-password', lan: { url: '', id: 'home' }, remote };

  function machine(connect: string | null) {
    useServers.setState({ servers: [server], activeId: server.id });
    fetchMock.mockImplementation(async (url: string) => {
      const parsed = new URL(url);
      if (parsed.pathname === '/api/alcance') return response({ enderecos: [], connect });
      if (parsed.pathname === '/api/connect/devices/self') return response({ device_id: 'dev1', token: 'device-token' });
      if (parsed.pathname === '/api/peers/identificador') return response({ identificador: 'home', lan_url: '' });
      if (parsed.pathname === '/api/peers/prova') {
        const device = parsed.searchParams.get('device') === 'dev1';
        const key = device ? createHash('sha256').update('device-token').digest('hex') : 'owner-password';
        const bound = device ? `|${parsed.host}` : '';
        return response({ identificador: 'home', prova: createHmac('sha256', key).update(`${parsed.searchParams.get('desafio')}|home${bound}`).digest('hex') });
      }
      return response([]);
    });
  }

  test('troca a senha na máquina com Connect e aprende a rota na conexão seguinte, sem tocar no Tailscale', async () => {
    machine(connectUrl);
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    await vi.waitFor(() => expect(useServers.getState().servers[0].credential).toBe('device'));
    await vi.waitFor(() => expect(created).toHaveLength(2));
    created[1].trigger('sessions', '[]');
    await vi.waitFor(() => expect(useServers.getState().servers[0].connect).toEqual({ url: connectUrl, id: 'home' }));

    expect(useServers.getState().servers[0]).toMatchObject({ token: 'device-token', deviceId: 'dev1', ownerToken: 'owner-password', remote });
    expect(fetchMock.mock.calls.filter(([url]) => String(url).endsWith('/api/connect/devices/self'))).toHaveLength(1);
    // A rota aprendida reabre a lista já por ela.
    await vi.waitFor(() => expect(created).toHaveLength(3));
    expect(created[2].url.startsWith(`${connectUrl}/api/sessions/events`)).toBe(true);
    release();
  });

  test('a rota do Connect que não se grava deixa a classe do erro no diário', async () => {
    machine(connectUrl);
    const diagnostics: Record<string, unknown>[] = [];
    configureDiag({ registrar: (entry) => { diagnostics.push({ ...entry }); }, novoReq: () => 'connect-teste' });
    const rememberDevice = useServers.getState().rememberDevice;
    onTestFinished(() => useServers.setState({ rememberDevice }));
    useServers.setState({ rememberDevice: () => { throw new SyntaxError('cofre ilegível'); } });
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    await vi.waitFor(() => expect(diagnostics).toContainEqual(expect.objectContaining({ evento: 'connect.rota_nao_gravada', classe: 'json_invalid' })),
      { timeout: 5000 });
    release();
  });

  test('Connect que liga com o app aberto pelo Tailscale troca a senha e reabre a lista pelo Connect', async () => {
    machine(connectUrl);
    const answer = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
    let connect: string | null = null;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) =>
      new URL(url).pathname === '/api/alcance' ? response({ enderecos: [], connect }) : answer(url, init));
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('connect', JSON.stringify({ host: null }));
    created[0].trigger('sessions', '[]');
    await vi.waitFor(() => expect(fetchMock.mock.calls.some(([url]) => String(url).endsWith('/api/alcance'))).toBe(true));
    await settle();
    expect(useServers.getState().servers[0].credential).toBeUndefined();

    // Mesmo dentro dos 30 s em que a leitura de `/api/alcance` fica guardada.
    connect = connectUrl;
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await vi.waitFor(() => expect(useServers.getState().servers[0].credential).toBe('device'));
    await vi.waitFor(() => expect(created).toHaveLength(2));
    created[1].trigger('sessions', '[]');
    await vi.waitFor(() => expect(created).toHaveLength(3));

    expect(useServers.getState().servers[0]).toMatchObject({ token: 'device-token', connect: { url: connectUrl, id: 'home' }, remote });
    expect(created[2].url.startsWith(`${connectUrl}/api/sessions/events`)).toBe(true);
    release();
  });

  test('o mesmo host de novo tenta outra vez quando a primeira leitura ainda não trazia o Connect', async () => {
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password' }] });
    const answer = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
    let connect: string | null = null;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) =>
      new URL(url).pathname === '/api/alcance' ? response({ enderecos: [], connect }) : answer(url, init));
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await settle();
    await settle();
    expect(useServers.getState().servers[0].connect).toBeUndefined();

    connect = connectUrl;
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await vi.waitFor(() => expect(useServers.getState().servers[0].connect).toMatchObject({ url: connectUrl, id: 'home' }));
    release();
  });

  test('evento connect repetido não troca a credencial de novo nem reabre a lista', async () => {
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password', connect: { url: connectUrl, id: 'home' } }] });
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    created[0].trigger('sessions', '[]');
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await settle();
    await settle();

    expect(created).toHaveLength(1);
    expect(fetchMock.mock.calls.some(([url]) => String(url).endsWith('/api/connect/devices/self'))).toBe(false);
    release();
  });

  test('evento connect durante a primeira leitura, que volta sem rota, ainda leva ao Connect', async () => {
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password' }] });
    const answer = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
    let connect: string | null = null;
    let releaseFirst: (() => void) | undefined;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (new URL(url).pathname !== '/api/alcance') return answer(url, init);
      const body = { enderecos: [], connect };
      // A primeira leitura sai antes do túnel e só volta depois do evento.
      if (!releaseFirst) await new Promise<void>((resolve) => { releaseFirst = resolve; });
      return response(body);
    });
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    await vi.waitFor(() => expect(releaseFirst).toBeDefined());
    connect = connectUrl;
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    releaseFirst?.();
    await vi.waitFor(() => expect(useServers.getState().servers[0].connect).toMatchObject({ url: connectUrl, id: 'home' }));
    release();
  });

  test('rota do Connect que falhou ao gravar é lida de novo no próximo aviso do host', async () => {
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password' }] });
    const rememberConnect = useServers.getState().rememberConnect;
    onTestFinished(() => useServers.setState({ rememberConnect }));
    let failOnce = true;
    useServers.setState({ rememberConnect: (...args: Parameters<typeof rememberConnect>) => {
      if (failOnce) { failOnce = false; throw new SyntaxError('cofre ilegível'); }
      return rememberConnect(...args);
    } });
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    await vi.waitFor(() => expect(failOnce).toBe(false));
    await settle();
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await vi.waitFor(() => expect(useServers.getState().servers[0].connect).toMatchObject({ url: connectUrl, id: 'home' }));
    release();
  });

  test('aviso do host com o alcance falhando na hora: a leitura se repete sozinha e acha o Connect', async () => {
    vi.useFakeTimers();
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password' }] });
    const answer = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
    let refusing = true;
    const reads = () => fetchMock.mock.calls.filter(([url]) => String(url).endsWith('/api/alcance')).length;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) =>
      new URL(url).pathname === '/api/alcance' && refusing ? response({}, 503) : answer(url, init));
    const release = useSessions.getState().retain();
    await vi.advanceTimersByTimeAsync(3000);
    expect(created).toHaveLength(1);
    created[0].trigger('sessions', '[]');
    await vi.advanceTimersByTimeAsync(0);
    const beforeEvent = reads();
    // O serviço manda o host uma vez só no stream aberto; a leitura que ele dispara falha.
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await vi.advanceTimersByTimeAsync(0);
    expect(reads()).toBe(beforeEvent + 1);
    expect(useServers.getState().servers[0].connect).toBeUndefined();

    refusing = false;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(useServers.getState().servers[0].connect).toEqual({ url: connectUrl, id: 'home' });
    release();
  });

  test('a repetição da leitura do Connect tem teto e para quando o aviso muda', async () => {
    vi.useFakeTimers();
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password' }] });
    const answer = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
    const reads = () => fetchMock.mock.calls.filter(([url]) => String(url).endsWith('/api/alcance')).length;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) =>
      new URL(url).pathname === '/api/alcance' ? response({}, 503) : answer(url, init));
    const release = useSessions.getState().retain();
    await vi.advanceTimersByTimeAsync(3000);
    created[0].trigger('sessions', '[]');
    await vi.advanceTimersByTimeAsync(0);
    const beforeEvent = reads();
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await vi.advanceTimersByTimeAsync(600_000);
    const retried = reads() - beforeEvent - 1;
    expect(retried).toBeGreaterThan(0);
    expect(retried).toBeLessThanOrEqual(3);

    const settledReads = reads();
    created[0].trigger('connect', JSON.stringify({ host: 'pc2.acme.hangar.dev.br' }));
    await vi.advanceTimersByTimeAsync(1000);
    created[0].trigger('connect', JSON.stringify({ host: null }));
    await vi.advanceTimersByTimeAsync(600_000);
    // Só a leitura do host novo: o aviso que virou nulo cancela a repetição dela.
    expect(reads()).toBe(settledReads + 1);
    expect(created).toHaveLength(1);
    release();
  });

  test('primeira lista seguida do evento connect lê o alcance uma vez só', async () => {
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password', connect: { url: connectUrl, id: 'home' } }] });
    const rememberConnect = useServers.getState().rememberConnect;
    onTestFinished(() => useServers.setState({ rememberConnect }));
    let stored = 0;
    useServers.setState({ rememberConnect: (...args: Parameters<typeof rememberConnect>) => { stored += 1; return rememberConnect(...args); } });
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    // O aviso chega depois de a leitura da lista gravar a rota.
    await vi.waitFor(() => expect(stored).toBe(1));
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await settle();
    await settle();

    expect(fetchMock.mock.calls.filter(([url]) => String(url).endsWith('/api/alcance'))).toHaveLength(1);
    expect(created).toHaveLength(1);
    release();
  });

  test('túnel que volta com o Connect já gravado tira a lista do Tailscale uma vez', async () => {
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password', connect: { url: connectUrl, id: 'home' } }] });
    const answer = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
    let tunnelUp = false;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) =>
      !tunnelUp && url.startsWith(connectUrl) ? response({}, 502) : answer(url, init));
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    expect(created[0].url.startsWith(connectUrl)).toBe(false);
    created[0].trigger('connect', JSON.stringify({ host: null }));
    created[0].trigger('sessions', '[]');
    await settle();

    tunnelUp = true;
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    await vi.waitFor(() => expect(created).toHaveLength(2));
    expect(created[1].url.startsWith(`${connectUrl}/api/sessions/events`)).toBe(true);
    // A lista reaberta anuncia o mesmo host: não reconecta de novo.
    created[1].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    created[1].trigger('sessions', '[]');
    await settle();
    await settle();
    expect(created).toHaveLength(2);
    release();
  });

  test('leitura do Connect vencida por um anúncio mais novo não grava a rota velha nem fecha a lista reaberta', async () => {
    machine(connectUrl);
    useServers.setState({ servers: [{ ...device, ownerToken: 'owner-password' }] });
    const answer = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
    const newerUrl = 'https://pc2.acme.hangar.dev.br';
    const reads: ((connect: string) => void)[] = [];
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (new URL(url).pathname !== '/api/alcance') return answer(url, init);
      return new Promise<Response>((resolve) => { reads.push((connect) => resolve(response({ enderecos: [], connect }))); });
    });
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('connect', JSON.stringify({ host: 'pc1.acme.hangar.dev.br' }));
    created[0].trigger('sessions', '[]');
    await vi.waitFor(() => expect(reads).toHaveLength(1));
    created[0].trigger('connect', JSON.stringify({ host: 'pc2.acme.hangar.dev.br' }));
    await vi.waitFor(() => expect(reads).toHaveLength(2));
    // A leitura do host novo volta primeiro e reabre a lista por ele; a do anterior chega depois.
    reads[1](newerUrl);
    await vi.waitFor(() => expect(created).toHaveLength(2));
    reads[0](connectUrl);
    await settle();
    await settle();

    expect(useServers.getState().servers[0].connect).toMatchObject({ url: newerUrl });
    expect(created).toHaveLength(2);
    expect(created[1].close).not.toHaveBeenCalled();
    release();
  });

  // Python atendendo a 8765, `devices.json` ilegível ou revogação: a lista responde 401 ao aparelho.
  function deviceRefused(saved: typeof server & { credential: 'device'; deviceId: string; ownerToken?: string }) {
    machine(connectUrl);
    useServers.setState({ servers: [saved], activeId: saved.id });
    const answer = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
    const state = { refusing: true };
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      const auth = new Headers(init?.headers).get('Authorization');
      return state.refusing && new URL(url).pathname === '/api/sessions' && auth === 'Bearer device-token' ? response({}, 401) : answer(url, init);
    });
    return state;
  }
  const device = { ...server, token: 'device-token', credential: 'device' as const, deviceId: 'dev1' };

  test('401 do aparelho volta à senha, reconecta e não promove de novo', async () => {
    deviceRefused({ ...device, ownerToken: 'owner-password' });
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(useServers.getState().servers[0]?.token).toBe('owner-password'));
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    await settle();
    await settle();

    expect(useServers.getState().servers).toHaveLength(1);
    expect(useServers.getState().servers[0]).toMatchObject({ connectOff: true, remote });
    expect(useServers.getState().servers[0].credential).toBeUndefined();
    expect(fetchMock.mock.calls.some(([url]) => String(url).endsWith('/api/connect/devices/self'))).toBe(false);
    release();
  });

  test('aparelho sem senha guardada fica desligado, não insiste, e Reconectar o religa', async () => {
    const state = deviceRefused(device);
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(useServers.getState().servers[0]?.disabled).toBe(true));
    await settle();

    expect(useServers.getState().servers).toHaveLength(1);
    expect(useServers.getState().aviso).toEqual({ tipo: 'token', label: server.label });
    expect(created).toHaveLength(0);
    await settle();
    expect(created).toHaveLength(0);

    state.refusing = false;
    useSessions.getState().reconnect();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    expect(useServers.getState().servers[0].disabled).toBe(false);
    release();
  });

  test('máquina sem Connect fica como está', async () => {
    machine(null);
    const release = useSessions.getState().retain();
    await vi.waitFor(() => expect(created).toHaveLength(1));
    created[0].trigger('sessions', '[]');
    await vi.waitFor(() => expect(fetchMock.mock.calls.some(([url]) => String(url).endsWith('/api/alcance'))).toBe(true));
    await settle();
    await settle();

    expect(useServers.getState().servers[0]).toEqual(server);
    expect(fetchMock.mock.calls.some(([url]) => String(url).endsWith('/api/connect/devices/self'))).toBe(false);
    expect(created).toHaveLength(1);
    release();
  });
});

test('dois retain() = um createEventSource; release dos dois = close() uma vez', async () => {
  const rel1 = useSessions.getState().retain();
  await settle();
  expect(created.length).toBe(1);
  const rel2 = useSessions.getState().retain();
  expect(created.length).toBe(1); // segundo retain não abre novo stream
  // ainda aberto
  expect(created[0].close).not.toHaveBeenCalled();
  rel1();
  expect(created[0].close).not.toHaveBeenCalled(); // ainda tem 1 consumidor
  rel2();
  expect(created[0].close).toHaveBeenCalledTimes(1);
});

test('um message com 2 sessões → rows com as duas', async () => {
  useSessions.getState().retain();
  await settle();
  const es = created[0] as unknown as FakeES & { trigger: (t: string, d: string) => void };
  const payload = JSON.stringify([
    { name: 'beta', state: 'idle', jsonl: '/tmp/beta.jsonl' },
    { name: 'alpha', state: 'awaiting_input', jsonl: '/tmp/alpha.jsonl' },
  ]);
  es.trigger('sessions', payload);
  expect(useSessions.getState().rows.map((s) => s.name).sort()).toEqual(['alpha', 'beta']);
});

test('linha que não mudou mantém o mesmo objeto quando outra sessão do servidor muda', async () => {
  useSessions.getState().retain();
  await settle();
  const es = created[0] as unknown as FakeES & { trigger: (t: string, d: string) => void };
  const beta = { name: 'beta', state: 'idle', jsonl: '/tmp/beta.jsonl', pair_peers: ['x'] };
  es.trigger('sessions', JSON.stringify([beta, { name: 'alpha', state: 'idle', jsonl: '/tmp/alpha.jsonl' }]));
  const before = useSessions.getState().rows;
  es.trigger('sessions', JSON.stringify([beta, { name: 'alpha', state: 'working', jsonl: '/tmp/alpha.jsonl' }]));
  const after = useSessions.getState().rows;
  const pick = (rows: typeof after, name: string) => rows.find((r) => r.name === name);
  expect(pick(after, 'beta')).toBe(pick(before, 'beta'));
  expect(pick(after, 'alpha')).not.toBe(pick(before, 'alpha'));
  expect(pick(after, 'alpha')?.state).toBe('working');
  expect(useSessions.getState().byServer[0].sessions).toContain(pick(before, 'beta'));
});

describe('lista ao vivo só com o que mudou', () => {
  const row = (name: string, state = 'idle') => ({ name, state, jsonl: `/tmp/${name}.jsonl` });
  const names = () => useSessions.getState().rows.map((r) => r.name);
  const find = (name: string) => useSessions.getState().rows.find((r) => r.name === name);
  const query = (es: FakeES) => new URL(es.url).searchParams;
  const send = (es: FakeES, frame: unknown) => es.trigger('sessions', JSON.stringify(frame));

  async function open(headers: Record<string, string> = { 'x-hangar-list-rev': 'r1' }) {
    fetchMock.mockResolvedValue({ ...response([row('a'), row('b'), row('c')]), headers: new Headers(headers) });
    const release = useSessions.getState().retain();
    await settle();
    return release;
  }

  test('parte do retrato do GET, troca só a linha que veio e segue a ordem e a saída', async () => {
    const release = await open();
    expect([query(created[0]).get('list_delta'), query(created[0]).get('list_rev')]).toEqual(['1', 'r1']);
    const [a, b, c] = ['a', 'b', 'c'].map(find);
    send(created[0], { base: 'r1', seq: 'r2', rows: [row('a', 'working')], removed: [] });
    expect(names()).toEqual(['a', 'b', 'c']);
    expect(find('a')).not.toBe(a);
    expect(find('a')?.state).toBe('working');
    expect(find('b')).toBe(b);
    send(created[0], { base: 'r2', seq: 'r3', rows: [row('d')], removed: ['b'], order: ['d', 'c', 'a'] });
    expect(names()).toEqual(['d', 'c', 'a']);
    expect(find('c')).toBe(c);
    expect(created).toHaveLength(1);
    release();
  });

  test('diferença vazia limpa o erro sem trocar as linhas', async () => {
    const release = await open();
    const a = find('a');
    created[0].trigger('sessions', '{torto');
    expect(useSessions.getState().byServer[0].error).toBe(m.sessao_erro_servidor());
    send(created[0], { base: 'r1', seq: 'r2', rows: [], removed: [] });
    expect(useSessions.getState().byServer[0].error).toBeNull();
    expect(names()).toEqual(['a', 'b', 'c']);
    expect(find('a')).toBe(a);
    release();
  });

  test('diferença sobre um retrato desconhecido reabre a conexão com a lista inteira, sem tirar as linhas da tela', async () => {
    const release = await open();
    send(created[0], { base: 'r9', seq: 'r10', rows: [row('a', 'working')], removed: ['b'] });
    expect(created[0].close).toHaveBeenCalled();
    expect(names()).toEqual(['a', 'b', 'c']);
    expect(find('a')?.state).toBe('idle');
    await settle();
    expect(created).toHaveLength(2);
    expect(query(created[1]).has('list_delta')).toBe(false);
    send(created[1], [row('a', 'working'), row('c')]);
    expect(names()).toEqual(['a', 'c']);
    // Só aquela conexão: a seguinte volta a pedir a diferença.
    useSessions.getState().setForeground(false);
    useSessions.getState().setForeground(true);
    await settle();
    expect(created).toHaveLength(3);
    expect(query(created[2]).get('list_delta')).toBe('1');
    release();
  });

  test('servidor antigo não dá retrato e manda a lista inteira a cada mudança', async () => {
    const release = await open({});
    expect(query(created[0]).has('list_rev')).toBe(false);
    const b = find('b');
    send(created[0], [row('a', 'working'), row('b')]);
    send(created[0], [row('a'), row('b')]);
    expect(names()).toEqual(['a', 'b']);
    expect(find('b')).toBe(b);
    expect(created).toHaveLength(1);
    release();
  });
});

test('app.pronto sai uma vez, com a primeira lista do servidor ativo', async () => {
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'pronto' });
  useSessions.getState().retain();
  await settle();
  (created[0] as unknown as { trigger: (t: string, d: string) => void }).trigger('sessions', '[]');
  const ready = registrar.mock.calls.filter(([e]) => e.evento === 'app.pronto');
  expect(ready).toEqual([[{ evento: 'app.pronto', ms: expect.any(Number), route: 'principal', servers: 1 }, 'http://localhost:8765']]);
  expect(Number.isInteger(ready[0][0].ms)).toBe(true);
});

test('app aberto sem servidor salvo não conta o pareamento como abertura', async () => {
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'pronto' });
  const saved = useServers.getState().servers[0];
  useServers.setState({ servers: [], activeId: null, ready: true });
  useSessions.getState().retain();
  await settle();
  useServers.setState({ servers: [saved], activeId: saved.id });
  await settle();
  (created.at(-1) as unknown as { trigger: (t: string, d: string) => void }).trigger('sessions', '[]');
  expect(registrar.mock.calls.filter(([e]) => e.evento === 'app.pronto')).toEqual([]);
});

test('primeira lista que falhou não manda app.pronto naquela execução', async () => {
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'pronto' });
  fetchMock.mockResolvedValue(response({}, 503));
  useSessions.getState().retain();
  await settle();
  fetchMock.mockResolvedValue(response([]));
  useSessions.getState().reconnect();
  await settle();
  expect(useSessions.getState().byServer[0].loaded).toBe(true);
  expect(registrar.mock.calls.filter(([e]) => e.evento === 'app.pronto')).toEqual([]);
});

test('mensagem malformada mantém última lista e mostra erro de dados, não queda de rede', async () => {
  useSessions.getState().retain();
  await settle();
  const es = created[0] as unknown as FakeES & { trigger: (t: string, d: string) => void };
  const good = JSON.stringify([{ name: 'x', state: 'idle', jsonl: '/j/x.jsonl' }]);
  es.trigger('sessions', good);
  expect(useSessions.getState().rows).toHaveLength(1);
  es.trigger('sessions', 'not-json');
  expect(useSessions.getState().byServer[0].loaded).toBe(true);
  expect(useSessions.getState().rows).toHaveLength(1);
  expect(useSessions.getState().byServer[0].error).toBe(m.sessao_erro_servidor());
  expect(estaDesligado('srv1')).toBe(false);
});

test('troca para outro activeId preserva retry; servidor novo abre só a própria conexão', async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-10-15T12:00:00Z'));
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'lista-teste' });
  const rel = useSessions.getState().retain();
  await settle();
  expect(created.length).toBe(1);
  const es = created[0] as unknown as FakeES & { trigger: (t: string, d: string) => void; onerror: ((e: unknown) => void) | null };
  // O recuo do stream é local, sem prazo persistido para o ativo.
  (es as unknown as { onerror: (e: unknown) => void }).onerror?.({});
  expect(registrar).toHaveBeenCalledWith(expect.objectContaining({ evento: 'lista.retentativa', espera_ms: 2000 }), 'http://localhost:8765');
  expect(created[0].close).toHaveBeenCalled();
  // em backoff, streams foi removido, mas retryTimer pendente
  expect(created.length).toBe(1);
  // mudança irrelevante (activeId) não deve reabrir
  useServers.setState({ activeId: 'outro' });
  expect(created.length).toBe(1);
  // mudança real: adiciona servidor novo → deve abrir só para o novo
  const s2 = { id: 'srv2', label: 'srv2', baseUrl: 'http://localhost:8766', token: 'tok2' };
  const cur = useServers.getState().servers;
  useServers.setState({ servers: [...cur, s2] });
  await settle();
  expect(created.length).toBe(2);
  expect((created[1] as unknown as { url: string }).url).toContain('localhost:8766');
  rel();
});

test('fundo preserva lista e hidden; volta sincroniza uma vez com refs compartilhadas', async () => {
  const first = [
    { name: 'visible', state: 'idle', jsonl: '/j/visible.jsonl' },
    { name: 'hidden', state: 'idle', jsonl: '/j/hidden.jsonl' },
  ];
  fetchMock.mockResolvedValue(response(first));
  const rel1 = useSessions.getState().retain();
  const rel2 = useSessions.getState().retain();
  await settle();
  useSessions.getState().markDeleting('srv1', 'hidden');
  useSessions.getState().setForeground(false);
  expect(created[0].close).toHaveBeenCalledTimes(1);
  expect(useSessions.getState().rows.map((s) => s.name)).toEqual(['visible']);
  expect(useSessions.getState().byServer[0].error).toBeNull();
  rel1();
  useSessions.getState().reconnect();
  await settle();
  expect(fetchMock).toHaveBeenCalledTimes(1);
  expect(created).toHaveLength(1);
  fetchMock.mockResolvedValue(response([...first, { name: 'new', state: 'working', jsonl: '/j/new.jsonl' }]));
  useSessions.getState().setForeground(true);
  useSessions.getState().setForeground(true);
  await settle();
  expect(fetchMock).toHaveBeenCalledTimes(2);
  expect(created).toHaveLength(2);
  expect(useSessions.getState().rows.map((s) => s.name)).toEqual(['visible', 'new']);
  rel2();
  expect(created[1].close).toHaveBeenCalledTimes(1);
});

test('retain no fundo e retorno sem consumidores não conectam', async () => {
  useSessions.getState().setForeground(false);
  const rel = useSessions.getState().retain();
  await settle();
  expect(fetchMock).not.toHaveBeenCalled();
  expect(created).toHaveLength(0);
  rel();
  useSessions.getState().setForeground(true);
  await settle();
  expect(fetchMock).not.toHaveBeenCalled();
  const next = useSessions.getState().retain();
  await settle();
  expect(created).toHaveLength(1);
  next();
});

test('pausa cancela retry; erro tardio do stream fechado não agenda outro', async () => {
  vi.useFakeTimers();
  const rel = useSessions.getState().retain();
  await settle();
  const old = created[0];
  old.onerror?.({});
  useSessions.getState().setForeground(false);
  old.onerror?.({});
  vi.advanceTimersByTime(60_000);
  await settle();
  expect(created).toHaveLength(1);
  expect(fetchMock).toHaveBeenCalledTimes(1);
  useSessions.getState().setForeground(true);
  await settle();
  expect(created).toHaveLength(2);
  old.trigger('sessions', JSON.stringify([{ name: 'late', state: 'idle' }]));
  expect(useSessions.getState().rows).toHaveLength(0);
  rel();
});

test('GET antigo não é abortado na pausa e não publica lista nem stream após a volta', async () => {
  const old = Promise.withResolvers<Response>();
  fetchMock.mockReturnValueOnce(old.promise);
  const rel = useSessions.getState().retain();
  await settle();
  const signal = fetchMock.mock.calls[0][1].signal as AbortSignal;
  useSessions.getState().setForeground(false);
  expect(signal.aborted).toBe(false);
  useSessions.getState().setForeground(true);
  await settle();
  expect(created).toHaveLength(1);
  expect(fetchMock).toHaveBeenCalledTimes(2);
  old.resolve(response([{ name: 'late', state: 'idle' }]));
  await settle();
  expect(useSessions.getState().rows).toHaveLength(0);
  expect(created).toHaveLength(1);
  expect(fetchMock).toHaveBeenCalledTimes(2);
  rel();
});

test.each([false, true])('rota antiga é descartada mesmo com retorno antes de resolver: %s', async (resumeEarly) => {
  const route = Promise.withResolvers<Response>();
  const target = { id: 'srv1', label: 'srv1', baseUrl: 'http://10.0.0.1:8765', token: 'tok' };
  useServers.setState({ servers: [target], activeId: target.id });
  fetchMock.mockReturnValueOnce(route.promise);
  const rel = useSessions.getState().retain();
  useSessions.getState().setForeground(false);
  if (resumeEarly) useSessions.getState().setForeground(true);
  route.resolve(response({}));
  await settle();
  if (!resumeEarly) {
    expect(created).toHaveLength(0);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    useSessions.getState().setForeground(true);
  }
  await settle();
  expect(created).toHaveLength(1);
  expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
    'http://10.0.0.1:8765/api/peers/identificador',
    'http://10.0.0.1:8765/api/peers/identificador',
    'http://10.0.0.1:8765/api/sessions?list_delta=1',
  ]);
  rel();
});

test.each([
  { pending: 'identificador', lan: undefined, abortAt: 4000, resumeEarly: false },
  { pending: 'prova', lan: { url: 'http://192.168.1.2:8765', id: 'home' }, abortAt: 800, resumeEarly: false },
  { pending: 'identificador', lan: undefined, abortAt: 4000, resumeEarly: true },
])('rota pendurada não bloqueia lista nem reconexão após 6s: $pending, retorno=$resumeEarly', async ({ pending, lan, abortAt, resumeEarly }) => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-10-17T12:00:00Z'));
  const controllers: AbortController[] = [];
  const timers: ReturnType<typeof setTimeout>[] = [];
  const timeout = vi.spyOn(AbortSignal, 'timeout').mockImplementation((ms) => {
    const controller = new AbortController();
    controllers.push(controller);
    timers.push(setTimeout(() => controller.abort(new DOMException('timeout', 'TimeoutError')), ms));
    return controller.signal;
  });
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'route-test' });
  const target = { id: 'srv1', label: 'srv1', baseUrl: 'http://10.0.0.1:8765', token: 'tok', lan };
  useServers.setState({ servers: [target], activeId: target.id });
  const hung = Promise.withResolvers<Response>();
  let hungSignal: AbortSignal | undefined;
  const unexpected: string[] = [];
  fetchMock.mockImplementation((url: string, init?: RequestInit) => {
    const path = new URL(url).pathname;
    if (path === `/api/peers/${pending}`) {
      hungSignal = init?.signal ?? undefined;
      // O sinal aborta de verdade, mas este transporte continua sem concluir.
      return hung.promise;
    }
    if (url === `${target.baseUrl}/api/peers/identificador`) {
      return Promise.resolve(response({ identificador: 'home', lan_url: lan?.url }));
    }
    if (url === `${target.baseUrl}/api/sessions?list_delta=1`) {
      return Promise.resolve(response([{ name: 'principal', state: 'working', jsonl: '/j/principal.jsonl' }]));
    }
    unexpected.push(url);
    return Promise.reject(new Error(`unexpected_request: ${url}`));
  });
  const listRequests = () => fetchMock.mock.calls.filter(([url]) => url === `${target.baseUrl}/api/sessions?list_delta=1`);
  const release = useSessions.getState().retain();
  try {
    await settle();
    expect(hungSignal?.aborted).toBe(false);
    if (resumeEarly) {
      await vi.advanceTimersByTimeAsync(1000);
      useSessions.getState().setForeground(false);
      useSessions.getState().setForeground(true);
    }
    await vi.advanceTimersByTimeAsync(abortAt - (resumeEarly ? 1000 : 0));
    expect(hungSignal?.aborted).toBe(true);
    expect(listRequests()).toHaveLength(0);
    expect(created).toHaveLength(0);
    expect(useSessions.getState().loading).toBe(true);
    await vi.advanceTimersByTimeAsync(5999 - abortAt);
    expect(listRequests()).toHaveLength(0);
    expect(created).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1);
    if (resumeEarly) await vi.advanceTimersByTimeAsync(1);
    if (lan) {
      expect(useSessions.getState().rows).toEqual([]);
      expect(useSessions.getState().loading).toBe(false);
      expect(listRequests()).toHaveLength(0);
      expect(created).toHaveLength(0);
      expect(fetchMock.mock.calls.every(([, init]) => !new Headers(init?.headers).has('Authorization'))).toBe(true);
      return;
    }
    if (resumeEarly) await vi.advanceTimersByTimeAsync(6000);
    expect(useSessions.getState().rows.map((row) => row.name)).toEqual(['principal']);
    expect(useSessions.getState().loading).toBe(false);
    expect(listRequests()).toHaveLength(1);
    expect(listRequests()[0][1].headers.Authorization).toBe('Bearer tok');
    expect(created).toHaveLength(1);
    expect(new URL(created[0].url).origin).toBe(target.baseUrl);
    expect(new URL(created[0].url).pathname).toBe('/api/sessions/events');
    expect(new URL(created[0].url).searchParams.get('token')).toBe('tok');
    expect(registrar).toHaveBeenCalledWith(expect.objectContaining({
      evento: 'rota.falhou', codigo: 'route_timeout', nivel: 'aviso',
    }), target.baseUrl);

    created[0].onerror?.({});
    expect(created[0].close).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1999);
    expect(created).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    // A conexão nova não reaproveita a decisão que expirou.
    await vi.advanceTimersByTimeAsync(6001);
    expect(listRequests()).toHaveLength(2);
    expect(created).toHaveLength(2);
    expect(new URL(created[1].url).origin).toBe(target.baseUrl);
    expect(useSessions.getState().loading).toBe(false);
    expect(useSessions.getState().byServer[0].error).toBeNull();
    created[1].trigger('sessions', '[{"name":"reconnected","state":"idle"}]');
    expect(useSessions.getState().rows.map((row) => row.name)).toEqual(['reconnected']);
    expect(fetchMock.mock.calls.filter(([url]) => new URL(url).pathname === `/api/peers/${pending}`)).toHaveLength(resumeEarly ? 3 : 2);
    const proofs = fetchMock.mock.calls.filter(([url]) => new URL(url).pathname === '/api/peers/prova');
    expect(proofs).toHaveLength(lan ? 1 : 0);
    for (const [, init] of proofs) {
      expect(new Headers(init?.headers).has('Authorization')).toBe(false);
      expect(init?.credentials).toBe('omit');
    }
    expect(unexpected).toEqual([]);
  } finally {
    release();
    hung.resolve(response({}, 503));
    await settle();
    for (const timer of timers) clearTimeout(timer);
    for (const controller of controllers) controller.abort();
    timeout.mockRestore();
    _resetRotasForTests();
  }
});

test('volta do segundo plano: com a lista já aberta, a segunda prova do Connect, mais lenta, ainda chega antes de a lista desistir da rota', async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-12-10T12:00:00Z'));
  const timers: ReturnType<typeof setTimeout>[] = [];
  const timeout = vi.spyOn(AbortSignal, 'timeout').mockImplementation((ms) => {
    const controller = new AbortController();
    timers.push(setTimeout(() => controller.abort(new DOMException('timeout', 'TimeoutError')), ms));
    return controller.signal;
  });
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'route-test' });
  const connect = 'https://home.acme.hangar.dev.br';
  const target = {
    id: 'srv1', label: 'srv1', baseUrl: 'https://home.tail.ts.net', token: 'device-token',
    credential: 'device' as const, deviceId: 'dev1', lan: { url: '', id: 'home' }, connect: { url: connect, id: 'home' },
  };
  useServers.setState({ servers: [target], activeId: target.id });
  const key = createHash('sha256').update('device-token').digest('hex');
  // Antes da pausa a prova responde na hora; na volta, a rede ainda acorda.
  let waking = false;
  let provas = 0;
  fetchMock.mockImplementation((url: string, init?: RequestInit) => {
    const parsed = new URL(url);
    if (parsed.origin !== connect) return Promise.reject(new TypeError('Network request failed'));
    if (parsed.pathname === '/api/peers/prova') {
      const desafio = parsed.searchParams.get('desafio');
      const prova = createHmac('sha256', key).update(`${desafio}|home|${parsed.host}`).digest('hex');
      if (!waking) return Promise.resolve(response({ identificador: 'home', prova }));
      // A primeira fica sem resposta até o prazo; a segunda leva 1,5 s.
      if (++provas === 1) return new Promise((_, reject) => init?.signal?.addEventListener('abort', () => reject(init.signal!.reason), { once: true }));
      return new Promise((resolve) => { timers.push(setTimeout(() => resolve(response({ identificador: 'home', prova })), 1500)); });
    }
    if (parsed.pathname === '/api/sessions') return Promise.resolve(response([{ name: 'principal', state: 'working', jsonl: '/j/principal.jsonl' }]));
    return Promise.reject(new Error(`unexpected_request: ${url}`));
  });
  const listReads = () => fetchMock.mock.calls.filter(([url]) => url === `${connect}/api/sessions?list_delta=1`).length;
  const release = useSessions.getState().retain();
  try {
    await settle();
    await vi.advanceTimersByTimeAsync(100);
    expect(baseOf(target)).toBe(connect);
    const streamsBefore = created.length;
    const readsBefore = listReads();
    useSessions.getState().setForeground(false);
    waking = true;
    useSessions.getState().setForeground(true);
    await settle();
    await vi.advanceTimersByTimeAsync(7000);
    expect(provas).toBe(2);
    expect(baseOf(target)).toBe(connect);
    expect(listReads()).toBeGreaterThan(readsBefore);
    expect(created.length).toBeGreaterThan(streamsBefore);
    expect(created.at(-1)!.url.startsWith(`${connect}/api/sessions/events`)).toBe(true);
    expect(useSessions.getState().byServer[0].error).toBeNull();
    expect(registrar).not.toHaveBeenCalledWith(expect.objectContaining({ evento: 'rota.falhou' }), expect.anything());
  } finally {
    release();
    for (const timer of timers) clearTimeout(timer);
    timeout.mockRestore();
    _resetRotasForTests();
  }
});

test('prova LAN tardia do token antigo não autoriza rota do token novo', async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-10-17T12:00:00Z'));
  const controllers: AbortController[] = [];
  const timers: ReturnType<typeof setTimeout>[] = [];
  const timeout = vi.spyOn(AbortSignal, 'timeout').mockImplementation((ms) => {
    const controller = new AbortController();
    controllers.push(controller);
    timers.push(setTimeout(() => controller.abort(new DOMException('timeout', 'TimeoutError')), ms));
    return controller.signal;
  });
  const target = {
    id: 'srv1', label: 'srv1', baseUrl: 'https://home.tail.ts.net', token: 'old-token',
    lan: { url: 'http://192.168.1.2:8765', id: 'home' },
  };
  useServers.setState({ servers: [target], activeId: target.id });
  const proof = Promise.withResolvers<Response>();
  const currentList = Promise.withResolvers<Response>();
  let challenge = '';
  let proofSignal: AbortSignal | undefined;
  const unexpected: string[] = [];
  fetchMock.mockImplementation((url: string, init?: RequestInit) => {
    const parsed = new URL(url);
    if (url === `${target.baseUrl}/api/peers/identificador`) return Promise.resolve(response({}));
    if (parsed.origin === target.lan.url && parsed.pathname === '/api/peers/prova') {
      challenge ||= parsed.searchParams.get('desafio') ?? '';
      proofSignal ??= init?.signal ?? undefined;
      return proof.promise;
    }
    if ([target.baseUrl, target.lan.url].includes(parsed.origin) && parsed.pathname === '/api/sessions') {
      return currentList.promise;
    }
    unexpected.push(url);
    return Promise.reject(new Error(`unexpected_request: ${url}`));
  });
  const listRequests = () => fetchMock.mock.calls.filter(([url]) => new URL(url).pathname === '/api/sessions');
  const release = useSessions.getState().retain();
  try {
    await settle();
    expect(challenge).toMatch(/^[a-f0-9]{32}$/);
    expect(proofSignal?.aborted).toBe(false);
    useServers.setState({ servers: [{ ...target, token: 'new-token' }] });
    await vi.advanceTimersByTimeAsync(6000);
    expect(proofSignal?.aborted).toBe(true);
    expect(created).toHaveLength(0);
    // Credencial nova exige sondagem nova; o resultado antigo não a autoriza.
    expect(fetchMock.mock.calls.map(([url]) => new URL(url).pathname).filter((path) => path.startsWith('/api/peers/'))).toEqual([
      '/api/peers/identificador', '/api/peers/prova', '/api/peers/identificador', '/api/peers/prova',
    ]);
    await vi.advanceTimersByTimeAsync(1000);
    proof.resolve(response({
      identificador: 'home',
      prova: createHmac('sha256', 'old-token').update(`${challenge}|home`).digest('hex'),
    }));
    await settle();
    // A prova pode chegar entre o GET principal e a abertura do stream.
    currentList.resolve(response([{ name: 'new-token', state: 'working', jsonl: '/j/new-token.jsonl' }]));
    await settle();
    expect(listRequests().map(([url]) => url)).toEqual([`${target.baseUrl}/api/sessions?list_delta=1`]);
    expect(new Headers(listRequests()[0][1].headers).get('Authorization')).toBe('Bearer new-token');
    expect(created).toHaveLength(1);
    expect(new URL(created[0].url).origin).toBe(target.baseUrl);
    expect(new URL(created[0].url).pathname).toBe('/api/sessions/events');
    expect(new URL(created[0].url).searchParams.get('token')).toBe('new-token');
    expect(fetchMock.mock.calls.filter(([url, init]) => new URL(url).origin === target.lan.url
      && new Headers(init?.headers).get('Authorization') === 'Bearer new-token')).toEqual([]);
    expect(useSessions.getState().rows.map((row) => row.name)).toEqual(['new-token']);
    expect(useSessions.getState().loading).toBe(false);
    expect(unexpected).toEqual([]);
  } finally {
    release();
    proof.resolve(response({}, 503));
    currentList.resolve(response([]));
    await settle();
    for (const timer of timers) clearTimeout(timer);
    for (const controller of controllers) controller.abort();
    timeout.mockRestore();
    _resetRotasForTests();
  }
});

test('troca de token durante GET descarta resposta antiga e usa destino capturado', async () => {
  const old = Promise.withResolvers<Response>();
  fetchMock.mockReturnValueOnce(old.promise);
  const rel = useSessions.getState().retain();
  await settle();
  const target = { ...useServers.getState().servers[0], token: 'new-token' };
  useServers.setState({ servers: [target], activeId: 'other' });
  old.resolve(response([{ name: 'late', state: 'idle' }]));
  await settle();
  expect(useSessions.getState().rows).toHaveLength(0);
  expect(created).toHaveLength(1);
  expect(created[0].url).toContain('token=new-token');
  expect(fetchMock.mock.calls[1][1].headers.Authorization).toBe('Bearer new-token');
  rel();
});

test('troca de endereço inativo cancela GET antigo sem registrar queda falsa e conecta o novo', async () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-10-16T12:00:00Z'));
  const first = useServers.getState().servers[0];
  const second = { ...first, id: 'srv2', baseUrl: 'http://localhost:8766', token: 'tok2' };
  const nextBase = 'http://localhost:8767';
  useServers.setState({ servers: [first, second] });
  const old = Promise.withResolvers<Response>();
  const current = Promise.withResolvers<Response>();
  let oldSignal: AbortSignal | undefined;
  const unexpected: string[] = [];
  const diagnostics: unknown[] = [];
  configureDiag({ registrar: (entry) => { if (entry.nivel === 'erro') diagnostics.push(entry); }, novoReq: () => 'lista-teste' });
  fetchMock.mockImplementation((url: string, init?: RequestInit) => {
    if (url === `${second.baseUrl}/api/sessions?list_delta=1`) {
      oldSignal = init?.signal ?? undefined;
      oldSignal?.addEventListener('abort', () => old.reject(new TypeError('cancelled_fetch')), { once: true });
      return old.promise;
    }
    if (url === `${nextBase}/api/sessions?list_delta=1`) return current.promise;
    if (url === `${first.baseUrl}/api/sessions?list_delta=1`) return Promise.resolve(response([{ name: 'healthy', state: 'working' }]));
    if (new URL(url).pathname === '/api/external-pairs') return Promise.resolve(response([]));
    unexpected.push(url);
    return Promise.reject(new Error(`unexpected_request: ${url}`));
  });
  const release = useSessions.getState().retain();
  try {
    await settle();
    expect(oldSignal?.aborted).toBe(false);
    const healthyStream = created.find((es) => es.url.startsWith(first.baseUrl));
    expect(healthyStream).toBeDefined();
    useServers.getState().update(second.id, { baseUrl: nextBase });
    await settle();
    expect(oldSignal?.aborted).toBe(true);
    expect(useServers.getState().activeId).toBe(first.id);
    expect.soft(retryAfterMs(second.id)).toBe(0);
    expect.soft(estaDesligado(second.id)).toBe(false);
    expect(fetchMock.mock.calls.filter(([url]) => url === `${nextBase}/api/sessions?list_delta=1`)).toHaveLength(1);
    expect(healthyStream?.close).not.toHaveBeenCalled();
    current.resolve(response([{ name: 'new-address', state: 'working' }]));
    await settle();
    expect(useSessions.getState().rows.map((row) => row.name).sort()).toEqual(['healthy', 'new-address']);
    expect(useSessions.getState().byServer.find((bucket) => bucket.server.id === second.id)?.error).toBeNull();
    expect(created.filter((es) => es.url.startsWith(nextBase))).toHaveLength(1);
    expect(created.some((es) => es.url.startsWith(second.baseUrl))).toBe(false);
    expect(retryAfterMs(second.id)).toBe(0);
    expect(estaDesligado(second.id)).toBe(false);
    expect(unexpected).toEqual([]);
    for (const entry of diagnostics) {
      expect(entry).toMatchObject({ evento: 'api.sem_rede', codigo: 'rede', detalhe: 'GET /api/sessions' });
    }
  } finally {
    release();
    old.resolve(response([]));
    current.resolve(response([]));
    await settle();
  }
});

test('remoção no fundo conserva outro servidor e retoma um stream por servidor restante', async () => {
  const first = useServers.getState().servers[0];
  const second = { ...first, id: 'srv2', baseUrl: 'http://localhost:8766', token: 'tok2' };
  useServers.setState({ servers: [first, second] });
  fetchMock.mockImplementation(async (url: string) => response([
    { name: url.includes('8766') ? 'second' : 'first', state: 'idle', jsonl: url },
  ]));
  const rel = useSessions.getState().retain();
  await settle();
  expect(created).toHaveLength(2);
  useSessions.getState().setForeground(false);
  useServers.setState({ servers: [second], activeId: second.id });
  expect(useSessions.getState().rows.map((s) => s.name)).toEqual(['second']);
  useSessions.getState().setForeground(true);
  await settle();
  expect(created).toHaveLength(3);
  expect(created[2].url).toContain('localhost:8766');
  expect(fetchMock).toHaveBeenCalledTimes(3);
  rel();
});

test('REST sem rede permite SSE recuperar e erro repetido agenda somente um retry', async () => {
  vi.useFakeTimers();
  fetchMock.mockRejectedValueOnce(new TypeError('offline'));
  const rel = useSessions.getState().retain();
  await settle();
  expect(useSessions.getState().byServer[0].error).toBe('offline');
  expect(created).toHaveLength(1);
  created[0].onerror?.({});
  created[0].onerror?.({});
  vi.advanceTimersByTime(1999);
  await settle();
  expect(created).toHaveLength(1);
  vi.advanceTimersByTime(1);
  await settle();
  expect(created).toHaveLength(2);
  expect(fetchMock).toHaveBeenCalledTimes(2);
  created[1].trigger('sessions', JSON.stringify([{ name: 'back', state: 'working' }]));
  expect(useSessions.getState().rows.map((s) => s.name)).toEqual(['back']);
  expect(useSessions.getState().byServer[0].error).toBeNull();
  rel();
});

test('list_error com linhas na tela vai ao diário e não desenha erro do servidor', async () => {
  const diagnostics: { evento?: string; codigo?: string }[] = [];
  configureDiag({ registrar: (entry) => { diagnostics.push(entry); }, novoReq: () => 'lista-teste' });
  const rel = useSessions.getState().retain();
  await settle();
  created[0].trigger('sessions', JSON.stringify([{ name: 'viva', state: 'working' }]));
  created[0].trigger('list_error', '{}');
  expect(useSessions.getState().rows.map((s) => s.name)).toEqual(['viva']);
  expect(useSessions.getState().byServer[0].error).toBeNull();
  expect(diagnostics).toContainEqual(expect.objectContaining({ evento: 'lista.falhou', codigo: 'produtor_falhou' }));
  rel();
});

test('list_error com linhas na tela tira o erro anterior do servidor, como no PWA', async () => {
  const rel = useSessions.getState().retain();
  await settle();
  created[0].trigger('sessions', JSON.stringify([{ name: 'viva', state: 'working' }]));
  created[0].trigger('sessions', '{torto');
  expect(useSessions.getState().byServer[0].error).toBe(m.sessao_erro_servidor());
  created[0].trigger('list_error', '{}');
  expect(useSessions.getState().rows.map((s) => s.name)).toEqual(['viva']);
  expect(useSessions.getState().byServer[0].error).toBeNull();
  rel();
});

test('evento keyring marca o chaveiro trancado do servidor e sobrevive à lista seguinte', async () => {
  const rel = useSessions.getState().retain();
  await settle();
  created[0].trigger('keyring', JSON.stringify({ state: 'locked' }));
  expect(useSessions.getState().byServer[0].keyringLocked).toBe(true);
  created[0].trigger('sessions', JSON.stringify([{ name: 'viva', state: 'working' }]));
  expect(useSessions.getState().byServer[0].keyringLocked).toBe(true);
  created[0].trigger('keyring', '{torto');
  expect(useSessions.getState().byServer[0].keyringLocked).toBe(true);
  created[0].trigger('keyring', JSON.stringify({ state: 'unlocked' }));
  expect(useSessions.getState().byServer[0].keyringLocked).toBe(false);
  rel();
});

test('evento login_expiring guarda as contas da máquina, mantém o último com frame torto e limpa com lista vazia', async () => {
  const rel = useSessions.getState().retain();
  await settle();
  const id = useSessions.getState().byServer[0].server.id;
  const accounts = [{ label: 'Felizardo 2', expires_at: 1765800000 }];
  created[0].trigger('login_expiring', JSON.stringify({ accounts }));
  expect(useSessions.getState().loginExpiring[id]?.accounts).toEqual(accounts);
  created[0].trigger('login_expiring', '{torto');
  expect(useSessions.getState().loginExpiring[id]?.accounts).toEqual(accounts);
  created[0].trigger('login_expiring', JSON.stringify({ accounts: [] }));
  expect(useSessions.getState().loginExpiring[id]?.accounts).toEqual([]);
  rel();
});

test('evento tags dá nome e conta à linha e sobrevive à lista seguinte e a frame torto', async () => {
  const rel = useSessions.getState().retain();
  await settle();
  created[0].trigger('sessions', JSON.stringify([{ name: 'viva', state: 'working', conta: 'claude:/c' }]));
  created[0].trigger('tags', JSON.stringify({ machine_id: 'casa', machine: { name: 'Casa', icon: 'house', color: 'blue' },
    accounts: { 'claude:/c': { name: 'ana', icon: 'key-round', color: null } } }));
  const row = () => useSessions.getState().rows[0];
  expect(row().serverLabel).toBe('Casa');
  expect(row().accountTag?.name).toBe('ana');
  created[0].trigger('sessions', JSON.stringify([{ name: 'viva', state: 'idle', conta: 'claude:/c' }]));
  expect(row().serverLabel).toBe('Casa');
  created[0].trigger('tags', '{torto');
  expect(row().accountTag?.name).toBe('ana');
  rel();
});

test('evento work_reviews guarda o resumo por servidor e sessão, sem trocar o que não mudou', async () => {
  const rel = useSessions.getState().retain();
  await settle();
  const row = (state: string, updated: string) => ({ review_id: 'r-7', state, badge: { text: 'mock: 2 para você', tone: 'warning' }, updated_at: updated });
  created[0].trigger('work_reviews', JSON.stringify({ reviews: { a: row('waiting', '2026-11-18T09:20:00Z'), b: row('running', '2026-11-18T09:00:00Z') } }));
  const reviews = () => workReviewSummaries().srv1;
  expect(reviews().a.state).toBe('waiting');
  expect(reviews().a.badge?.text).toBe('mock: 2 para você');
  const b = reviews().b;
  created[0].trigger('work_reviews', JSON.stringify({ reviews: { a: row('applying', '2026-11-18T09:30:00Z'), b: row('running', '2026-11-18T09:00:00Z') } }));
  expect(reviews().a.state).toBe('applying');
  expect(reviews().b).toBe(b);
  created[0].trigger('work_reviews', '{torto');
  expect(reviews().a.state).toBe('applying');
  // Sessão fora do evento perdeu a revisão: o chip some.
  created[0].trigger('work_reviews', JSON.stringify({ reviews: { b: row('running', '2026-11-18T09:00:00Z') } }));
  expect(reviews().a).toBeUndefined();
  rel();
});

test('list_error sem lista na tela mantém o aviso de bloqueio do servidor', async () => {
  const rel = useSessions.getState().retain();
  await settle();
  created[0].trigger('list_error', '{}');
  expect(useSessions.getState().rows).toEqual([]);
  expect(useSessions.getState().byServer[0].error).toBe(m.sessao_erro_servidor());
  rel();
});

describe('recusas e recuperação da lista', () => {
  const outageKey = 'hangar_servidores_desligados';
  const repliesKey = 'hangar_servidores_responderam';
  const startKey = 'hangar_quedas';
  const second = { id: 'srv2', label: 'srv2', baseUrl: 'http://localhost:8766', token: 'tok2' };

  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-10-15T12:00:00Z'));
  });

  async function advance(ms: number) {
    vi.advanceTimersByTime(ms);
    await settle();
  }

  test.each(['REST', 'SSE'])('401 %s remove só o destino não ativo e deixa aviso de token, sem retry', async (transport) => {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, second] });
    if (transport === 'REST') fetchMock.mockImplementation(async (url: string) => response([], url.includes('8766') ? 401 : 200));
    const rel = useSessions.getState().retain();
    await settle();
    if (transport === 'SSE') created.find((es) => es.url.includes('8766'))!.onerror?.({ xhrStatus: 401 });
    await settle();
    expect(useServers.getState().servers).toEqual([first]);
    expect(useServers.getState().aviso).toEqual({ tipo: 'token', label: second.label });
    expect(created[0].close).not.toHaveBeenCalled();
    const calls = fetchMock.mock.calls.length;
    await advance(1_800_000);
    expect(fetchMock).toHaveBeenCalledTimes(calls);
    rel();
  });

  test('queda gravada antes de reabrir o app mantém o início dela, sem nova janela de aviso', async () => {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, second] });
    const since = Date.now() - 3_600_000;
    prefs.set(outageKey, JSON.stringify({ srv2: { failures: 6, retryAt: Date.now() + 600_000 } }));
    prefs.set(startKey, JSON.stringify({ srv2: since }));
    const rel = useSessions.getState().retain();
    await settle();
    const bucket = useSessions.getState().byServer.find((b) => b.server.id === 'srv2')!;
    expect(bucket.error).toBe('offline');
    expect(bucket.offlineSince).toBe(since);
    rel();
  });

  test('o ativo, sem prazo, conta a queda do início gravado; só a lista boa a encerra', async () => {
    const since = Date.now() - 3_600_000;
    prefs.set(startKey, JSON.stringify({ srv1: since }));
    fetchMock.mockRejectedValue(new TypeError('offline'));
    const rel = useSessions.getState().retain();
    await settle();
    const bucket = () => useSessions.getState().byServer.find((b) => b.server.id === 'srv1')!;
    expect(bucket().error).toBe('offline');
    expect(bucket().offlineSince).toBe(since);
    created.at(-1)!.trigger('ping', '');
    expect(JSON.parse(prefs.getString(startKey)!).srv1).toBe(since);
    created.at(-1)!.trigger('sessions', '[]');
    expect(prefs.getString(startKey)).toBeUndefined();
    rel();
  });

  test('401 antigo não remove token substituído enquanto o GET estava em voo', async () => {
    const old = Promise.withResolvers<Response>();
    fetchMock.mockReturnValueOnce(old.promise);
    const rel = useSessions.getState().retain();
    await settle();
    const server = { ...useServers.getState().servers[0], token: 'fresh' };
    useServers.setState({ servers: [server] });
    old.resolve(response({}, 401));
    await settle();
    expect(useServers.getState().servers).toEqual([server]);
    expect(useServers.getState().aviso).toBeNull();
    expect(created).toHaveLength(1);
    expect(created[0].url).toContain('token=fresh');
    rel();
  });

  test.each(['REST', 'SSE'])('403 %s conserva tokens e voltaforeground libera uma tentativa, sem loop', async (transport) => {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, second] });
    fetchMock.mockImplementation(async (url: string) => response([{ name: url.includes('8766') ? 'stale-second' : 'first', state: 'idle' }], transport === 'REST' && url.includes('8766') ? 403 : 200));
    let rel = useSessions.getState().retain();
    await settle();
    if (transport === 'SSE') created.find((es) => es.url.includes('8766'))!.onerror?.({ xhrStatus: 403 });
    expect(useServers.getState().servers).toEqual([first, second]);
    expect(useServers.getState().aviso).toBeNull();
    expect(useSessions.getState().byServer.find((b) => b.server.id === second.id)?.error).toBe(m.lista_acesso_recusado());
    expect(useSessions.getState().rows.some((r) => r.serverId === second.id)).toBe(false);
    expect(estaDesligado(second.id)).toBe(false);
    const callsToSecond = () => fetchMock.mock.calls.filter(([url]) => String(url).includes('8766')).length;
    const calls = callsToSecond();
    fetchMock.mockImplementation(async (url: string) => response([], url.includes('8766') ? 403 : 200));
    useSessions.getState().setForeground(false);
    useSessions.getState().setForeground(true);
    await settle();
    expect(callsToSecond()).toBe(calls + 1);
    rel();
    rel = useSessions.getState().retain();
    await advance(1_800_000);
    expect(callsToSecond()).toBe(calls + 1);
    fetchMock.mockResolvedValue(response([]));
    const healthy = created.at(-1)!;
    useSessions.getState().reconnect();
    await settle();
    expect(callsToSecond()).toBe(calls + 2);
    expect(healthy.close).not.toHaveBeenCalled();
    rel();
  });

  test('403 é liberado quando a máquina volta, sem reabrir saudável nem antecipar outro prazo', async () => {
    const first = useServers.getState().servers[0];
    const third = { ...second, id: 'srv3', baseUrl: 'http://localhost:8767' };
    useServers.setState({ servers: [first, second, third] });
    prefs.set(outageKey, JSON.stringify({ srv3: { failures: 4, retryAt: Date.now() + 60_000 } }));
    fetchMock.mockImplementation(async (url: string) => response([], url.includes('8766') ? 403 : 200));
    const rel = useSessions.getState().retain();
    await settle();
    registrarFalha(second.id);
    registrarSucesso(second.id);
    await settle();
    expect(fetchMock.mock.calls.filter(([url]) => String(url).includes('8766'))).toHaveLength(2);
    expect(created[0].close).not.toHaveBeenCalled();
    expect(retryAfterMs(third.id)).toBe(60_000);
    await advance(5000);
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(useServers.getState().servers).toEqual([first, second, third]);
    rel();
  });

  test.each(['REST', 'SSE'])('401/410 de convite %s encerra sem apagar entrada nem aviso de token', async (transport) => {
    const invite = { ...second, invite: true };
    useServers.setState({ servers: [invite], activeId: null });
    if (transport === 'REST') fetchMock.mockResolvedValue(response({}, 401));
    const rel = useSessions.getState().retain();
    await settle();
    if (transport === 'SSE') created[0].onerror?.({ xhrStatus: 410 });
    await advance(1_800_000);
    expect(useServers.getState().servers).toEqual([{ ...invite, inviteEnded: true }]);
    expect(useServers.getState().aviso).toBeNull();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    rel();
  });

  test('ativo escala recuo local sem persistir nem dobrar falha REST + SSE; ping não zera', async () => {
    fetchMock.mockRejectedValue(new TypeError('offline'));
    let rel = useSessions.getState().retain();
    await settle();
    for (const [index, delay] of [2000, 5000, 30000, 60000, 60000].entries()) {
      created[index].onerror?.({});
      if (index === 1) {
        rel();
        rel = useSessions.getState().retain();
        await settle();
      }
      await advance(delay - 1);
      expect(created).toHaveLength(index + 1);
      await advance(1);
      expect(created).toHaveLength(index + 2);
      expect(estaDesligado('srv1')).toBe(false);
      expect(prefs.getString(outageKey)).toBeUndefined();
    }
    created.at(-1)!.trigger('ping', '');
    created.at(-1)!.onerror?.({});
    await advance(59_999);
    expect(created).toHaveLength(6);
    await advance(1);
    expect(created).toHaveLength(7);
    rel();
  });

  test('inativo sem resposta respeita sequência persistida de 2s até teto de 1min, uma queda por tentativa', async () => {
    useServers.setState({ activeId: null });
    fetchMock.mockRejectedValue(new TypeError('offline'));
    const rel = useSessions.getState().retain();
    await settle();
    const delays = [2000, 5000, 30000, 60000, 60000, 60000];
    for (const [index, delay] of delays.entries()) {
      if (index < 3) {
        created[index].onerror?.({});
        created[index].onerror?.({});
      }
      expect(retryAfterMs('srv1')).toBe(delay);
      expect(JSON.parse(prefs.getString(outageKey)!).srv1.failures).toBe(Math.min(index + 1, 4));
      const attempts = fetchMock.mock.calls.length;
      await advance(delay - 1);
      expect(fetchMock).toHaveBeenCalledTimes(attempts);
      await advance(1);
      expect(fetchMock.mock.calls.length).toBeGreaterThan(attempts);
      expect(created).toHaveLength(Math.min(index + 2, 3));
    }
    rel();
  });

  test('máquina recente fica em 30s mesmo depois de deixar de abrir SSE', async () => {
    useServers.setState({ activeId: null });
    registrarSucesso('srv1');
    fetchMock.mockRejectedValue(new TypeError('offline'));
    const rel = useSessions.getState().retain();
    await settle();
    for (const delay of [2000, 5000]) {
      created.at(-1)!.onerror?.({});
      await advance(delay);
    }
    created.at(-1)!.onerror?.({});
    expect(retryAfterMs('srv1')).toBe(30000);
    await advance(30000);
    expect(retryAfterMs('srv1')).toBe(30000);
    expect(created).toHaveLength(3);
    rel();
  });

  function offlineSecondServer(check: { estado: string }, firstAnswers = true) {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, second], activeId: first.id });
    fetchMock.mockImplementation(async (url: string) => {
      if (url.startsWith(second.baseUrl) || !firstAnswers) throw new TypeError('offline');
      if (url.includes('/api/peers/check')) return response({ identificador: '', motivo: '', tempo_ms: 1, ...check });
      return response([]);
    });
    return () => fetchMock.mock.calls.filter(([url]) => String(url).startsWith(second.baseUrl)).length;
  }

  async function failSecondServerThreeTimes() {
    for (const delay of [2000, 5000, 30000]) {
      created.filter((es) => es.url.includes('8766')).at(-1)!.onerror?.({});
      await advance(delay);
    }
  }

  const connectUrl = 'https://pc2.acme.hangar.dev.br';
  const deviceServer = {
    ...second, baseUrl: 'https://maq2.tail.ts.net:8766', token: 'device-token', credential: 'device' as const, deviceId: 'dev2',
    lan: { url: '', id: 'maq2' }, connect: { url: connectUrl, id: 'maq2' },
  };

  function serverBehindConnect(connectAnswers: boolean) {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, deviceServer], activeId: first.id });
    fetchMock.mockImplementation(async (url: string) => {
      const parsed = new URL(url);
      if (url.startsWith(deviceServer.baseUrl)) throw new TypeError('offline');
      if (parsed.origin === connectUrl && !connectAnswers) throw new TypeError('offline');
      if (parsed.origin === connectUrl && parsed.pathname === '/api/peers/prova') {
        const key = createHash('sha256').update('device-token').digest('hex');
        return response({ identificador: 'maq2', prova: createHmac('sha256', key).update(`${parsed.searchParams.get('desafio')}|maq2|${parsed.host}`).digest('hex') });
      }
      if (url.includes('/api/peers/check')) return response({ identificador: '', motivo: '', tempo_ms: 1, estado: 'falhou' });
      return response([]);
    });
    return () => fetchMock.mock.calls.map(([url]) => String(url)).filter((url) => url.startsWith(`${connectUrl}/api/peers/prova`));
  }

  test('tries the connect route before parking a server', async () => {
    const proofs = serverBehindConnect(true);
    const rel = useSessions.getState().retain();
    for (let i = 0; i < 4; i++) await settle();
    created.find((es) => es.url.includes('8765'))!.trigger('sessions', '[]');

    expect(proofs()[0]).toContain('device=dev2');
    expect(baseOf(deviceServer)).toBe(connectUrl);
    expect(created.some((es) => es.url.startsWith(connectUrl))).toBe(true);
    expect(isServerParked('srv2')).toBe(false);
    rel();
  });

  test('só para o servidor depois de o Connect também falhar', async () => {
    const proofs = serverBehindConnect(false);
    // O Connect sem resposta ganha uma segunda prova 1 s depois, antes de a decisão desistir dele.
    const connectRetried = async () => {
      for (let i = 0; i < 4; i++) await settle();
      await advance(1000);
      for (let i = 0; i < 4; i++) await settle();
    };
    const rel = useSessions.getState().retain();
    await connectRetried();
    created.find((es) => es.url.includes('8765'))!.trigger('sessions', '[]');
    for (const delay of [2000, 5000, 30000]) {
      expect(isServerParked('srv2')).toBe(false);
      created.filter((es) => es.url.includes('8766')).at(-1)!.onerror?.({});
      await advance(delay);
      await connectRetried();
    }

    expect(isServerParked('srv2')).toBe(true);
    expect(proofs().length).toBeGreaterThanOrEqual(3);
    rel();
  });

  test('inativo desligado com outro respondendo para de tentar e volta pela máquina ligada', async () => {
    const check = { estado: 'falhou' };
    const attempts = offlineSecondServer(check);
    const rel = useSessions.getState().retain();
    await settle();
    created.find((es) => !es.url.includes('8766'))!.trigger('sessions', '[]');
    await failSecondServerThreeTimes();
    expect(isServerParked('srv2')).toBe(true);
    const parkedAttempts = attempts();
    await advance(1_800_000);
    expect(attempts()).toBe(parkedAttempts);
    useSessions.getState().setForeground(false);
    useSessions.getState().setForeground(true);
    await settle();
    expect(attempts()).toBe(parkedAttempts);
    check.estado = 'ok';
    await advance(10_000);
    await settle();
    expect(isServerParked('srv2')).toBe(false);
    expect(attempts()).toBeGreaterThan(parkedAttempts);
    rel();
  });

  test('reconectar tira o servidor parado da espera', async () => {
    const attempts = offlineSecondServer({ estado: 'falhou' });
    const rel = useSessions.getState().retain();
    await settle();
    created.find((es) => !es.url.includes('8766'))!.trigger('sessions', '[]');
    await failSecondServerThreeTimes();
    const parkedAttempts = attempts();
    useSessions.getState().reconnect();
    await settle();
    expect(isServerParked('srv2')).toBe(false);
    expect(attempts()).toBeGreaterThan(parkedAttempts);
    rel();
  });

  test('outra tela que pede o servidor parado reabre a lista dele', async () => {
    const attempts = offlineSecondServer({ estado: 'falhou' });
    const rel = useSessions.getState().retain();
    await settle();
    created.find((es) => !es.url.includes('8766'))!.trigger('sessions', '[]');
    await failSecondServerThreeTimes();
    const parkedAttempts = attempts();
    retentarAgora('srv2');
    await settle();
    expect(isServerParked('srv2')).toBe(false);
    expect(attempts()).toBeGreaterThan(parkedAttempts);
    rel();
  });

  test('sem nenhum servidor respondendo é o túnel do aparelho: ninguém para', async () => {
    offlineSecondServer({ estado: 'falhou' }, false);
    const rel = useSessions.getState().retain();
    await settle();
    await failSecondServerThreeTimes();
    expect(isServerParked('srv2')).toBe(false);
    rel();
  });

  describe('aviso do Connect de que a máquina em queda de rede voltou', () => {
    const service = 'https://connect.test';
    const host = 'pc1.acme.hangar.dev.br';
    const eventsUrl = `${service}/v1/machines/events`;
    const online = (machineHost = host) => JSON.stringify({ machine_id: 'pc1', host: machineHost });
    const notices = () => created.filter((es) => es.url === eventsUrl);
    const machineStreams = () => created.filter((es) => es.url !== eventsUrl);

    // Só a máquina, sem nenhuma outra respondendo: ela não para e fica na espera longa.
    function lostMachine(withAccount = true) {
      const machine = { ...useServers.getState().servers[0], connect: { url: `https://${host}`, id: 'pc1' } };
      useServers.setState({ servers: [machine], activeId: null });
      const state = { up: false };
      if (withAccount) setConnectAccount(async () => ({ serviceUrl: service, token: 'account-token' }));
      fetchMock.mockImplementation(async () => {
        if (!state.up) throw new TypeError('offline');
        return response([]);
      });
      const attempts = () => fetchMock.mock.calls.filter(([url]) => url === `${machine.baseUrl}/api/sessions?list_delta=1`).length;
      return { state, attempts };
    }

    // Quatro quedas de rede seguidas: a quinta tentativa só sai 60 s depois.
    async function fourDrops() {
      const rel = useSessions.getState().retain();
      await settle();
      for (const [index, delay] of [2000, 5000, 30000].entries()) {
        machineStreams()[index].onerror?.({});
        await advance(delay);
      }
      expect(retryAfterMs('srv1')).toBe(60_000);
      return rel;
    }

    test('abre um stream só com máquina esperando e conta guardada', async () => {
      lostMachine();
      const rel = useSessions.getState().retain();
      await settle();
      expect(notices()).toHaveLength(0);
      machineStreams()[0].onerror?.({});
      await settle();
      expect(notices()).toHaveLength(1);
      expect(notices()[0].opts.headers).toEqual({ Authorization: 'Bearer account-token' });
      await advance(120_000);
      expect(notices()).toHaveLength(1);
      rel();
    });

    test('online do host da máquina tenta de novo na hora', async () => {
      const { state, attempts } = lostMachine();
      const rel = await fourDrops();
      const before = attempts();
      state.up = true;
      notices().at(-1)!.trigger('online', online());
      await settle();
      expect(attempts()).toBe(before + 1);
      expect(useSessions.getState().byServer[0].error).toBeNull();
      rel();
    });

    test('online de outra máquina não mexe na espera', async () => {
      const { state, attempts } = lostMachine();
      const rel = await fourDrops();
      const before = attempts();
      state.up = true;
      notices().at(-1)!.trigger('online', online('pc2.acme.hangar.dev.br'));
      await settle();
      expect(attempts()).toBe(before);
      rel();
    });

    test('a máquina de volta fecha o stream', async () => {
      const { state } = lostMachine();
      const rel = await fourDrops();
      const stream = notices().at(-1)!;
      state.up = true;
      stream.trigger('online', online());
      await settle();
      expect(stream.close).toHaveBeenCalled();
      await advance(120_000);
      expect(notices().at(-1)).toBe(stream);
      rel();
    });

    test('segundo plano fecha o stream e a volta reabre', async () => {
      lostMachine();
      const rel = await fourDrops();
      const stream = notices().at(-1)!;
      const count = notices().length;
      useSessions.getState().setForeground(false);
      expect(stream.close).toHaveBeenCalled();
      await advance(120_000);
      expect(notices()).toHaveLength(count);
      useSessions.getState().setForeground(true);
      await settle();
      expect(notices()).toHaveLength(count + 1);
      rel();
    });

    test('sem conta no aparelho não abre stream nenhum', async () => {
      lostMachine(false);
      const rel = await fourDrops();
      await advance(300_000);
      expect(notices()).toHaveLength(0);
      rel();
    });

    test('erro reabre em 5 s, 10 s, 30 s e 60 s, com uma entrada no diário', async () => {
      lostMachine();
      const failures: unknown[] = [];
      configureDiag({ registrar: (entry) => { if (entry.codigo === 'connect_events') failures.push(entry); }, novoReq: () => '' });
      const rel = await fourDrops();
      for (const wait of [5000, 10_000, 30_000, 60_000, 60_000]) {
        const count = notices().length;
        notices().at(-1)!.onerror?.({});
        await advance(wait - 1);
        expect(notices()).toHaveLength(count);
        await advance(1);
        expect(notices()).toHaveLength(count + 1);
      }
      expect(failures).toHaveLength(1);
      rel();
    });

    test('401 não reabre até a conta mudar', async () => {
      lostMachine();
      const rel = await fourDrops();
      const count = notices().length;
      notices().at(-1)!.onerror?.({ xhrStatus: 401 });
      await advance(600_000);
      expect(notices()).toHaveLength(count);
      setConnectAccount(async () => ({ serviceUrl: service, token: 'new-token' }));
      await advance(1_800_000);
      expect(notices()).toHaveLength(count + 1);
      expect(notices().at(-1)!.opts.headers).toEqual({ Authorization: 'Bearer new-token' });
      rel();
    });

    const listUrl = `${service}/v1/machines`;
    const listings = () => fetchMock.mock.calls.filter(([url]) => url === listUrl).length;
    // O serviço inscreve o stream antes de responder: a abertura é o sinal de que ele já recebe os avisos.
    async function opened() {
      notices().at(-1)!.trigger('open', '');
      await settle();
    }
    // O serviço responde a leitura das máquinas com o túnel dela no estado de `state.up`; `vps.up` falso derruba a leitura.
    function serviceLists(state: { up: boolean }, vps = { up: true }) {
      const machineFetch = fetchMock.getMockImplementation() as (url: string, init?: RequestInit) => Promise<Response>;
      fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
        if (url !== listUrl) return machineFetch(url, init);
        if (!vps.up) throw new TypeError('offline');
        const body = JSON.stringify([{ machine_id: 'pc1', name: 'pc1', host, online: state.up }]);
        return { ok: true, status: 200, text: async () => body, json: async () => JSON.parse(body) } as Response;
      });
    }

    test('máquina já online quando o stream abre reconecta sem evento', async () => {
      const { state, attempts } = lostMachine();
      serviceLists(state);
      const back: unknown[] = [];
      configureDiag({ registrar: (entry) => { if (entry.codigo === 'connect_online') back.push(entry); }, novoReq: () => '' });
      const rel = await fourDrops();
      await opened();
      expect(listings()).toBe(1);
      const before = attempts();
      state.up = true;
      notices().at(-1)!.onerror?.({});
      await advance(5000);
      await opened();
      expect(listings()).toBe(2);
      expect(attempts()).toBe(before + 1);
      expect(useSessions.getState().byServer[0].error).toBeNull();
      expect(back).toHaveLength(1);
      rel();
    });

    test('leitura das máquinas que falha não derruba o stream e vai ao diário uma vez', async () => {
      const { state, attempts } = lostMachine();
      const failures: unknown[] = [];
      configureDiag({ registrar: (entry) => { if (entry.codigo === 'connect_events') failures.push(entry); }, novoReq: () => '' });
      const rel = await fourDrops();
      const stream = notices().at(-1)!;
      await opened();
      expect(listings()).toBe(1);
      expect(failures).toHaveLength(1);
      await advance(120_000);
      expect(stream.close).not.toHaveBeenCalled();
      expect(notices()).toHaveLength(1);
      stream.onerror?.({});
      await advance(5000);
      await opened();
      expect(listings()).toBe(2);
      expect(failures).toHaveLength(1);
      const before = attempts();
      state.up = true;
      notices().at(-1)!.trigger('online', online());
      await settle();
      expect(attempts()).toBe(before + 1);
      rel();
    });

    test('máquina que cai e volta com a VPS fora não pula a espera de reabertura', async () => {
      const { state } = lostMachine();
      const rel = useSessions.getState().retain();
      await settle();
      machineStreams()[0].onerror?.({});
      await settle();
      expect(notices()).toHaveLength(1);
      notices()[0].onerror?.({});
      // Volta e cai de novo antes dos 5 s da espera.
      state.up = true;
      await advance(2000);
      expect(useSessions.getState().byServer[0].error).toBeNull();
      state.up = false;
      machineStreams().at(-1)!.onerror?.({});
      await settle();
      expect(notices()).toHaveLength(1);
      await advance(2999);
      expect(notices()).toHaveLength(1);
      await advance(1);
      expect(notices()).toHaveLength(2);
      // O recuo segue de onde estava: a próxima espera é de 10 s, não de 5 s.
      notices().at(-1)!.onerror?.({});
      await advance(9999);
      expect(notices()).toHaveLength(2);
      await advance(1);
      expect(notices()).toHaveLength(3);
      rel();
    });

    test('online com a máquina ainda fora registra a volta uma vez por queda', async () => {
      lostMachine();
      const back: unknown[] = [];
      configureDiag({ registrar: (entry) => { if (entry.codigo === 'connect_online') back.push(entry); }, novoReq: () => '' });
      const rel = await fourDrops();
      for (let i = 0; i < 3; i++) {
        notices().at(-1)!.trigger('online', online());
        await advance(1000);
      }
      expect(back).toHaveLength(1);
      rel();
    });

    test('sair da conta fecha o stream dela, e o aviso que ainda chegar não tenta a máquina', async () => {
      const { state, attempts } = lostMachine();
      const rel = await fourDrops();
      const stream = notices().at(-1)!;
      const count = notices().length;
      setConnectAccount(async () => null);
      connectAccountChanged();
      expect(stream.close).toHaveBeenCalled();
      const before = attempts();
      state.up = true;
      stream.trigger('online', online());
      await settle();
      expect(attempts()).toBe(before);
      await advance(300_000);
      expect(notices()).toHaveLength(count);
      rel();
    });

    test('trocar de conta troca o stream pelo da conta nova', async () => {
      lostMachine();
      const rel = await fourDrops();
      const stream = notices().at(-1)!;
      setConnectAccount(async () => ({ serviceUrl: service, token: 'other-token' }));
      connectAccountChanged();
      expect(stream.close).toHaveBeenCalled();
      await settle();
      expect(notices().at(-1)).not.toBe(stream);
      expect(notices().at(-1)!.opts.headers).toEqual({ Authorization: 'Bearer other-token' });
      rel();
    });

    test('a leitura das máquinas espera o stream abrir: a que saísse antes perderia o aviso de antes da inscrição', async () => {
      const { state, attempts } = lostMachine();
      serviceLists(state);
      const rel = await fourDrops();
      expect(listings()).toBe(0);
      // A máquina entra depois da leitura e antes de o serviço inscrever o stream: só a leitura depois da abertura a vê.
      state.up = true;
      const before = attempts();
      notices().at(-1)!.trigger('open', '');
      await settle();
      expect(listings()).toBe(1);
      expect(attempts()).toBe(before + 1);
      rel();
    });

    test('máquina parada volta pelo aviso', async () => {
      const first = useServers.getState().servers[0];
      const parked = { ...second, connect: { url: `https://${host}`, id: 'pc1' } };
      useServers.setState({ servers: [first, parked], activeId: first.id });
      setConnectAccount(async () => ({ serviceUrl: service, token: 'account-token' }));
      const state = { up: false };
      fetchMock.mockImplementation(async (url: string) => {
        if (url.includes('/api/peers/check')) return response({ identificador: '', motivo: '', tempo_ms: 1, estado: 'falhou' });
        if (url.startsWith(parked.baseUrl) && !state.up) throw new TypeError('offline');
        return response([]);
      });
      const attempts = () => fetchMock.mock.calls.filter(([url]) => url === `${parked.baseUrl}/api/sessions?list_delta=1`).length;
      const rel = useSessions.getState().retain();
      await settle();
      machineStreams().find((es) => !es.url.includes('8766'))!.trigger('sessions', '[]');
      await failSecondServerThreeTimes();
      expect(isServerParked('srv2')).toBe(true);
      const before = attempts();
      state.up = true;
      notices().at(-1)!.trigger('online', online());
      await settle();
      expect(isServerParked('srv2')).toBe(false);
      expect(attempts()).toBeGreaterThan(before);
      rel();
    });
  });

  test('volta ao app tenta na hora mesmo depois de três falhas seguidas', async () => {
    useServers.setState({ activeId: null });
    registrarSucesso('srv1');
    fetchMock.mockRejectedValue(new TypeError('offline'));
    const rel = useSessions.getState().retain();
    await settle();
    for (const delay of [2000, 5000]) {
      created.at(-1)!.onerror?.({});
      await advance(delay);
    }
    created.at(-1)!.onerror?.({});
    const attempts = fetchMock.mock.calls.length;
    useSessions.getState().setForeground(false);
    useSessions.getState().setForeground(true);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(attempts + 1);
    // Ainda fora: a contagem não recomeçou, e a próxima automática espera o teto.
    await advance(59_999);
    expect(fetchMock).toHaveBeenCalledTimes(attempts + 1);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(attempts + 2);
    rel();
  });

  test('uma máquina que volta da queda de rede chama na hora as outras que esperavam', async () => {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, second], activeId: null });
    let network = false;
    fetchMock.mockImplementation(async () => {
      if (!network) throw new TypeError('offline');
      return response([]);
    });
    const rel = useSessions.getState().retain();
    await settle();
    for (const delay of [2000, 5000, 30000]) {
      for (const url of ['8765', '8766']) created.filter((es) => es.url.includes(url)).at(-1)?.onerror?.({});
      await advance(delay);
    }
    network = true;
    const attempts = () => fetchMock.mock.calls.filter(([url]) => String(url).startsWith(second.baseUrl)).length;
    const before = attempts();
    // Só a primeira é chamada; a volta dela é que solta a segunda.
    registrarSucesso('srv1');
    await settle();
    expect(attempts()).toBe(before);
    created.filter((es) => es.url.includes('8765')).at(-1)!.trigger('sessions', '[]');
    await settle();
    expect(attempts()).toBe(before + 1);
    expect(useSessions.getState().byServer.map((b) => b.error)).toEqual([null, null]);
    rel();
  });

  test('falha REST já contada não sobe de novo se SSE falhar depois de expirar o prazo', async () => {
    useServers.setState({ activeId: null });
    fetchMock.mockRejectedValue(new TypeError('offline'));
    const rel = useSessions.getState().retain();
    await settle();
    await advance(3000);
    created[0].onerror?.({});
    expect(JSON.parse(prefs.getString(outageKey)!).srv1.failures).toBe(1);
    rel();
  });

  test('prazo guardado sobrevive à recarga e ao retain; expirar não comprova recuperação', async () => {
    useServers.setState({ activeId: null });
    prefs.set(outageKey, JSON.stringify({ srv1: { failures: 4, retryAt: Date.now() + 60_000 } }));
    let rel = useSessions.getState().retain();
    await settle();
    expect(fetchMock).not.toHaveBeenCalled();
    await advance(10_000);
    rel();
    rel = useSessions.getState().retain();
    await advance(49_999);
    expect(fetchMock).not.toHaveBeenCalled();
    expect(estaDesligado('srv1')).toBe(true);
    fetchMock.mockRejectedValue(new TypeError('offline'));
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(JSON.parse(prefs.getString(outageKey)!).srv1.failures).toBe(4);
    rel();
  });

  test('primeira abertura após carregar servidores libera recente, mas retain seguinte conserva nova espera', async () => {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [], activeId: null, ready: false });
    prefs.set(outageKey, JSON.stringify(Object.fromEntries([first, second].map((s) => [s.id, { failures: 4, retryAt: Date.now() + 60_000 }]))));
    prefs.set(repliesKey, JSON.stringify({ srv1: Date.now() - 1000 }));
    fetchMock.mockRejectedValue(new TypeError('offline'));
    let rel = useSessions.getState().retain();
    await settle();
    expect(fetchMock).not.toHaveBeenCalled();
    useServers.setState({ servers: [first, second], ready: true });
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0][0]).toContain('8765/api/sessions');
    expect(retryAfterMs('srv1')).toBe(2000);
    expect(retryAfterMs('srv2')).toBe(60_000);
    created[0].onerror?.({});
    rel();
    rel = useSessions.getState().retain();
    await advance(1999);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(retryAfterMs('srv1')).toBe(5000);
    rel();
  });

  test('volta tenta todas na hora; fundo ignora falhas e não grava', async () => {
    const first = useServers.getState().servers[0];
    const third = { ...second, id: 'srv3', baseUrl: 'http://localhost:8767' };
    useServers.setState({ servers: [first, second, third] });
    prefs.set(outageKey, JSON.stringify(Object.fromEntries([first, second, third].map((s) => [s.id, { failures: 4, retryAt: Date.now() + 60_000 }]))));
    prefs.set(repliesKey, JSON.stringify({ srv2: Date.now() - 1000, srv3: Date.now() - 25 * 60 * 60_000 }));
    const late = Promise.withResolvers<Response>();
    fetchMock.mockReturnValueOnce(late.promise);
    const rel = useSessions.getState().retain();
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    useSessions.getState().setForeground(false);
    const stored = prefs.getString(outageKey);
    late.reject(new TypeError('late network failure'));
    await settle();
    registrarFalha('srv2');
    expect(prefs.getString(outageKey)).toBe(stored);
    await advance(5000);
    useSessions.getState().setForeground(true);
    await settle();
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
      'http://localhost:8765/api/sessions?list_delta=1',
      'http://localhost:8766/api/sessions?list_delta=1',
      'http://localhost:8765/api/sessions?list_delta=1',
      'http://localhost:8766/api/sessions?list_delta=1',
      'http://localhost:8767/api/sessions?list_delta=1',
    ]);
    expect(retryAfterMs('srv3')).toBe(0);
    rel();
  });

  test.each([false, true])('GET inativo cancelado não grava queda, inclusive se rejeitar após voltar: %s', async (resumeEarly) => {
    useServers.setState({ activeId: null });
    const late = Promise.withResolvers<Response>();
    fetchMock.mockReturnValueOnce(late.promise);
    const rel = useSessions.getState().retain();
    await settle();
    useSessions.getState().setForeground(false);
    if (resumeEarly) useSessions.getState().setForeground(true);
    late.reject(new TypeError('late offline'));
    await settle();
    expect(estaDesligado('srv1')).toBe(false);
    expect(prefs.getString(outageKey)).toBeUndefined();
    await advance(60_000);
    expect(fetchMock).toHaveBeenCalledTimes(resumeEarly ? 2 : 1);
    fetchMock.mockRejectedValue(new TypeError('offline'));
    if (resumeEarly) {
      created.at(-1)!.onerror?.({});
      useSessions.getState().reconnect();
    } else useSessions.getState().setForeground(true);
    await settle();
    expect(retryAfterMs('srv1')).toBe(2000);
    expect(JSON.parse(prefs.getString(outageKey)!).srv1.failures).toBe(1);
    rel();
  });

  test.each([false, true])('503 de GET cancelado não cria recuo HTTP na volta: %s', async (resumeEarly) => {
    useServers.setState({ activeId: null });
    const late = Promise.withResolvers<Response>();
    fetchMock.mockReturnValueOnce(late.promise).mockResolvedValue(response({}, 503));
    const rel = useSessions.getState().retain();
    await settle();
    useSessions.getState().setForeground(false);
    if (resumeEarly) useSessions.getState().setForeground(true);
    late.resolve(response({}, 503));
    await settle();
    if (!resumeEarly) useSessions.getState().setForeground(true);
    await settle();
    expect(created).toHaveLength(0);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    await advance(1999);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(created).toHaveLength(0);
    rel();
  });

  test('reiniciar o estado da lista restaura o prazo MMKV em vez de iniciar outra tentativa', async () => {
    const server = useServers.getState().servers[0];
    useServers.setState({ activeId: null });
    fetchMock.mockRejectedValue(new TypeError('offline'));
    const release = useSessions.getState().retain();
    await settle();
    created[0].onerror?.({});
    release();
    const stored = prefs.getString(outageKey);
    expect(stored).toBeDefined();
    // Desliga só o armazenamento antes de zerar a memória: o reset não apaga o prazo guardado.
    definirArmazem(null);
    _resetSessionsForTests();
    definirArmazem(cooldownStorage);
    useServers.setState({ servers: [server], activeId: null, ready: true });
    const rel = useSessions.getState().retain();
    await settle();
    expect(prefs.getString(outageKey)).toBe(stored);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    await advance(1999);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(retryAfterMs(server.id)).toBe(5000);
    rel();
  });

  test('máquina recente limita recuo de rede a 30s; ping confirma vida sem zerar recuo local nem reabrir stream', async () => {
    useServers.setState({ activeId: null });
    registrarSucesso('srv1');
    fetchMock.mockRejectedValue(new TypeError('offline'));
    const rel = useSessions.getState().retain();
    await settle();
    for (const delay of [2000, 5000]) {
      created.at(-1)!.onerror?.({});
      expect(retryAfterMs('srv1')).toBe(delay);
      await advance(delay);
    }
    const count = created.length;
    expect(estaDesligado('srv1')).toBe(true);
    created.at(-1)!.trigger('ping', '');
    await settle();
    expect(estaDesligado('srv1')).toBe(false);
    expect(created).toHaveLength(count);
    expect(created.at(-1)!.close).not.toHaveBeenCalled();
    created.at(-1)!.onerror?.({});
    expect(retryAfterMs('srv1')).toBe(2000);
    rel();
  });

  test.each([400, 404, 405, 410, 408, 429, 500, 502, 503, 530].flatMap((status) =>
    ['REST', 'SSE'].map((transport) => ({ status, transport }))))('HTTP $status $transport repete com recuo local, sem virar offline ou contar REST + SSE duas vezes', async ({ status, transport }) => {
    useServers.setState({ activeId: null });
    fetchMock.mockResolvedValue(response(transport === 'REST' ? {} : [], transport === 'REST' ? status : 200));
    const rel = useSessions.getState().retain();
    await settle();
    for (const [index, delay] of [2000, 5000, 30000].entries()) {
      if (transport === 'SSE') {
        created[index].onerror?.({ xhrStatus: status });
        created[index].onerror?.({ xhrStatus: status });
      } else expect(created).toHaveLength(0);
      expect(estaDesligado('srv1')).toBe(false);
      expect(retryAfterMs('srv1')).toBe(0);
      expect(useSessions.getState().byServer[0].error).toBe(m.sessao_erro_servidor());
      await advance(delay - 1);
      expect(fetchMock).toHaveBeenCalledTimes(index + 1);
      expect(useSessions.getState().byServer[0].error).not.toBe('offline');
      await advance(1);
      expect(fetchMock).toHaveBeenCalledTimes(index + 2);
    }
    rel();
  });

  test.each([
    ['REST', false], ['SSE', false], ['REST', true], ['SSE', true],
  ] as const)('503 %s contínuo, ativo=%s, progride até 1min sem ping/recuperação core zerarem recuo HTTP', async (transport, active) => {
    useServers.setState({ activeId: active ? 'srv1' : null });
    fetchMock.mockResolvedValue(response(transport === 'REST' ? {} : [], transport === 'REST' ? 503 : 200));
    const rel = useSessions.getState().retain();
    await settle();
    const delays = [2000, 5000, 30000, 60000, 60000, 60000];
    for (const [index, delay] of delays.entries()) {
      if (transport === 'SSE') {
        created[index].trigger('ping', '');
        created[index].trigger('list_error', '{}');
        created[index].trigger('sessions', 'broken-json');
        created[index].onerror?.({ xhrStatus: 503 });
      } else expect(created).toHaveLength(0);
      registrarFalha('srv1');
      registrarSucesso('srv1');
      await settle();
      expect(estaDesligado('srv1')).toBe(false);
      expect(useSessions.getState().byServer[0].error).toBe(m.sessao_erro_servidor());
      await advance(delay - 1);
      expect(fetchMock).toHaveBeenCalledTimes(index + 1);
      await advance(1);
      expect(fetchMock).toHaveBeenCalledTimes(index + 2);
    }
    if (transport === 'REST') {
      fetchMock.mockResolvedValue(response([]));
      await advance(60_000);
    }
    const calls = fetchMock.mock.calls.length;
    created.at(-1)!.trigger('sessions', '[]');
    created.at(-1)!.onerror?.({ xhrStatus: 503 });
    await advance(1999);
    expect(fetchMock).toHaveBeenCalledTimes(calls);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(calls + 1);
    rel();
  });

  test.each([
    ['7', 7000], ['Thu, 15 Oct 2026 12:00:07 GMT', 7000], ['invalid', 2000],
    ['Thu, 15 Oct 2026 11:59:00 GMT', 2000], ['999999999999', 1800000],
    ['9'.repeat(400), 1800000], ['Thu, 15 Oct 2099 12:00:00 GMT', 1800000],
  ] as const)('429 REST respeita Retry-After %s sem abrir SSE nem ultrapassar 30min', async (retryAfter, delay) => {
    useServers.setState({ activeId: null });
    fetchMock.mockResolvedValue({ ...response({}, 429), headers: new Headers({ 'Retry-After': retryAfter }) });
    const rel = useSessions.getState().retain();
    await settle();
    expect(created).toHaveLength(0);
    fetchMock.mockResolvedValue(response({}, 503));
    await advance(delay - 1);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(created).toHaveLength(0);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(created).toHaveLength(0);
    fetchMock.mockResolvedValue(response([]));
    await advance(4999);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(created).toHaveLength(1);
    rel();
  });

  test('voltaforeground ignora prazo HTTP uma vez sem zerar a contagem', async () => {
    useServers.setState({ activeId: null });
    fetchMock.mockResolvedValue(response({}, 503));
    const rel = useSessions.getState().retain();
    await settle();
    expect(created).toHaveLength(0);
    await advance(500);
    useSessions.getState().setForeground(false);
    useSessions.getState().setForeground(true);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(created).toHaveLength(0);
    await advance(4999);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(created).toHaveLength(0);
    rel();
  });

  test.each([
    { event: {}, error: 'offline', offline: true },
    { event: { xhrStatus: 503 }, error: m.sessao_erro_servidor(), offline: false },
  ])('erro SSE após REST 200 distingue rede de HTTP sem zerar recuo: $error', async ({ event, error, offline }) => {
    useServers.setState({ activeId: null });
    fetchMock.mockResolvedValue(response([]));
    const rel = useSessions.getState().retain();
    await settle();
    for (const [index, delay] of [2000, 5000, 30000].entries()) {
      expect(useSessions.getState().byServer[0].error).toBeNull();
      created[index].onerror?.(event);
      expect(useSessions.getState().byServer[0].error).toBe(error);
      expect(estaDesligado('srv1')).toBe(offline);
      expect(useSessions.getState().rows).toEqual([]);
      expect(created[index].close).toHaveBeenCalledTimes(1);
      await advance(delay - 1);
      expect(created).toHaveLength(index + 1);
      expect(fetchMock).toHaveBeenCalledTimes(index + 1);
      await advance(1);
      expect(created).toHaveLength(index + 2);
      expect(fetchMock).toHaveBeenCalledTimes(index + 2);
    }
    rel();
  });

  test.each([
    { failure: 'rede', error: 'offline', offline: true },
    { failure: 'HTTP 503', error: m.sessao_erro_servidor(), offline: false },
    { failure: 'constructor', error: 'offline', offline: true },
  ].flatMap((failure) => ['foreground', 'retain'].map((resume) => ({ ...failure, resume }))))(
    'classificação da falha sobrevive a $resume durante recuo: $failure', async ({ failure, error, offline, resume }) => {
      useServers.setState({ activeId: null });
      if (offline) fetchMock.mockRejectedValue(new TypeError('offline'));
      if (failure === 'constructor') configureApi({
        getBaseUrl: () => '', getToken: () => null, onUnauthorized: () => {}, origin: null,
        createEventSource: () => { throw new Error('stream_unavailable'); },
      });
      let rel = useSessions.getState().retain();
      await settle();
      if (failure !== 'constructor') created[0].onerror?.(offline ? {} : { xhrStatus: 503 });
      expect(useSessions.getState().byServer[0].error).toBe(error);
      expect(estaDesligado('srv1')).toBe(offline);
      expect(retryAfterMs('srv1')).toBe(offline ? 2000 : 0);
      await advance(500);
      if (!offline) fetchMock.mockResolvedValue(response({}, 503));
      if (resume === 'foreground') {
        useSessions.getState().setForeground(false);
        useSessions.getState().setForeground(true);
      } else {
        rel();
        rel = useSessions.getState().retain();
      }
      await settle();
      expect(fetchMock).toHaveBeenCalledTimes(resume === 'foreground' ? 2 : 1);
      expect(created).toHaveLength(failure === 'constructor' ? 0 : offline && resume === 'foreground' ? 2 : 1);
      expect(useSessions.getState().byServer[0].error).toBe(error);
      expect(estaDesligado('srv1')).toBe(offline);
      expect(retryAfterMs('srv1')).toBe(offline ? resume === 'foreground' ? 2000 : 1500 : 0);
      rel();
    },
  );

  test.each([
    { xhrStatus: 503 }, { xhrStatus: 200, type: 'close' }, {}, { type: 'close' }, { type: 'timeout' },
  ])('REST 200 e ping não zeram recuo após erro SSE $xhrStatus/$type; só lista SSE válida zera', async (error) => {
    useServers.setState({ activeId: null });
    fetchMock.mockResolvedValue(response([{ name: 'rest', state: 'idle' }]));
    const rel = useSessions.getState().retain();
    await settle();
    for (const [index, delay] of [2000, 5000, 30000].entries()) {
      expect(useSessions.getState().rows.map((row) => row.name)).toEqual(['rest']);
      expect(useSessions.getState().byServer[0].error).toBeNull();
      created[index].trigger('ping', '');
      created[index].onerror?.(error);
      created[index].onerror?.(error);
      expect(created[index].close).toHaveBeenCalledTimes(1);
      expect(useSessions.getState().byServer[0].error).not.toBeNull();
      if (error.xhrStatus) {
        expect(useSessions.getState().byServer[0].error).toBe(m.sessao_erro_servidor());
        expect(estaDesligado('srv1')).toBe(false);
      }
      await advance(delay - 1);
      expect(created).toHaveLength(index + 1);
      expect(fetchMock).toHaveBeenCalledTimes(index + 1);
      await advance(1);
      expect(created).toHaveLength(index + 2);
      expect(fetchMock).toHaveBeenCalledTimes(index + 2);
    }
    created[3].trigger('sessions', '[{"name":"live","state":"working"}]');
    expect(useSessions.getState().rows.map((row) => row.name)).toEqual(['live']);
    expect(useSessions.getState().byServer[0].error).toBeNull();
    created[3].onerror?.(error);
    await advance(1999);
    expect(created).toHaveLength(4);
    await advance(1);
    expect(created).toHaveLength(5);
    rel();
  });

  test('falha ao abrir EventSource escala mesmo após lista REST válida', async () => {
    useServers.setState({ activeId: null });
    const open = vi.fn(() => { throw new Error('stream_unavailable'); });
    configureApi({
      getBaseUrl: () => useServers.getState().active()?.baseUrl ?? '',
      getToken: () => useServers.getState().active()?.token ?? null,
      onUnauthorized: () => {},
      origin: null,
      createEventSource: open,
    });
    const rel = useSessions.getState().retain();
    await settle();
    for (const [index, delay] of [2000, 5000, 30000].entries()) {
      expect(useSessions.getState().byServer[0].error).toBe('offline');
      expect(estaDesligado('srv1')).toBe(true);
      await advance(delay - 1);
      expect(open).toHaveBeenCalledTimes(index + 1);
      expect(fetchMock).toHaveBeenCalledTimes(index + 1);
      await advance(1);
      expect(open).toHaveBeenCalledTimes(index + 2);
      expect(fetchMock).toHaveBeenCalledTimes(index + 2);
    }
    rel();
  });

  test.each(['REST', 'SSE'])('reconnect manual após faixa alta %s volta ao primeiro recuo sem reabrir saudável', async (transport) => {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, second] });
    fetchMock.mockImplementation(async (url: string) => response([], transport === 'REST' && url.includes('8766') ? 503 : 200));
    const rel = useSessions.getState().retain();
    await settle();
    const healthy = created[0];
    for (const delay of [2000, 5000, 30000, 60000]) {
      if (transport === 'SSE') created.at(-1)!.onerror?.({ xhrStatus: 503 });
      await advance(delay);
    }
    if (transport === 'SSE') created.at(-1)!.onerror?.({ xhrStatus: 503 });
    const calls = fetchMock.mock.calls.length;
    useSessions.getState().reconnect();
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(calls + 1);
    expect(healthy.close).not.toHaveBeenCalled();
    if (transport === 'SSE') created.at(-1)!.onerror?.({ xhrStatus: 503 });
    await advance(1999);
    expect(fetchMock).toHaveBeenCalledTimes(calls + 1);
    await advance(1);
    expect(fetchMock).toHaveBeenCalledTimes(calls + 2);
    rel();
  });

  test('novo ativo sai do prazo antigo sem reabrir o stream saudável do outro', async () => {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, second] });
    prefs.set(outageKey, JSON.stringify({ srv2: { failures: 9, retryAt: Date.now() + 1_800_000 } }));
    const rel = useSessions.getState().retain();
    await settle();
    expect(created).toHaveLength(1);
    useServers.getState().setActive(second.id);
    await settle();
    expect(created).toHaveLength(2);
    expect(created[0].close).not.toHaveBeenCalled();
    rel();
  });

  test('recuperação externa libera só o timer do destino e remoção/token novo esquecem só sua marca', async () => {
    const first = useServers.getState().servers[0];
    useServers.setState({ servers: [first, second], activeId: null });
    prefs.set(outageKey, JSON.stringify(Object.fromEntries([first, second].map((s) => [s.id, { failures: 4, retryAt: Date.now() + 60_000 }]))));
    const rel = useSessions.getState().retain();
    await settle();
    registrarSucesso('srv1');
    await settle();
    expect(created).toHaveLength(1);
    expect(retryAfterMs('srv2')).toBe(60_000);
    useServers.setState({ servers: [first, { ...second, token: 'new' }] });
    await settle();
    expect(created).toHaveLength(2);
    expect(created[0].close).not.toHaveBeenCalled();
    useServers.getState().remove('srv2');
    expect(estaDesligado('srv2')).toBe(false);
    rel();
  });
});

describe('pares de fora', () => {
  const CASA = 'https://casa.ts.net:8443';
  const pair = (token = 'tp', session = 'web') => ({ local_session: 'api', alias: 'casa', owner: 'Ana', session, address: CASA, token });
  const minha = (externals: unknown[]) => [{ name: 'api', state: 'idle', jsonl: '/j/api.jsonl', pair_gid: 'g1',
    pair_externals: externals }];
  let pares: unknown[];
  let deFora: unknown;
  let encerrado = false;

  beforeEach(() => {
    avisos.length = 0;
    setPairNotice((t) => avisos.push(t));
    encerrado = false;
    pares = [pair()];
    deFora = [{ name: 'web', state: 'working', jsonl: '/c/web.jsonl', guest_kind: 'pair' }];
    fetchMock.mockImplementation(async (url: string) => {
      if (url.includes('/api/external-pairs')) return response(pares);
      if (url.includes('/api/guest/attach')) return response({ ok: true });
      if (url.startsWith(CASA)) return encerrado ? ({ ok: false, status: 410, json: async () => ({}) } as Response) : response(deFora);
      return response(minha([{ alias: 'casa', owner: 'Ana', session: 'web', address: CASA, level: 'view', pending: false }]));
    });
  });

  test('a sessão de fora entra no grupo do servidor próprio, sem seção da entrada temporária', async () => {
    const rel = useSessions.getState().retain();
    for (let i = 0; i < 4; i++) await settle();
    const { rows, byServer } = useSessions.getState();
    expect(byServer.map((b) => b.server.id)).toEqual(['srv1']);
    const web = rows.find((r) => r.name === 'web');
    expect(web?.outside).toMatchObject({ owner: 'Ana', localServerId: 'srv1', localSession: 'api' });
    expect(web?.pair_gid).toBe('g1');
    expect(useServers.getState().servers.find((s) => s.ephemeral)?.token).toBe('tp');
    rel();
  });

  test('segundo par na mesma máquina liga o token dele à entrada que já existe', async () => {
    pares = [pair('t1'), pair('t2', 'docs')];
    const rel = useSessions.getState().retain();
    for (let i = 0; i < 4; i++) await settle();
    const attach = fetchMock.mock.calls.find(([url]) => String(url).includes('/api/guest/attach'));
    expect(attach?.[0]).toContain(CASA);
    expect(JSON.parse(String((attach?.[1] as RequestInit).body))).toEqual({ token: 't2' });
    rel();
  });

  test('par que some entre duas leituras avisa que o dono saiu', async () => {
    const rel = useSessions.getState().retain();
    for (let i = 0; i < 4; i++) await settle();
    pares = [];
    created[0].trigger('sessions', JSON.stringify(minha([])));
    for (let i = 0; i < 4; i++) await settle();
    expect(avisos.some((t) => t.includes('Ana'))).toBe(true);
    expect(useServers.getState().servers.some((s) => s.ephemeral)).toBe(false);
    rel();
  });

  test('quem saiu pelo próprio menu não recebe o aviso', async () => {
    const rel = useSessions.getState().retain();
    for (let i = 0; i < 4; i++) await settle();
    markLeavingPair('casa', 'web');
    pares = [];
    created[0].trigger('sessions', JSON.stringify(minha([])));
    for (let i = 0; i < 4; i++) await settle();
    expect(avisos).toEqual([]);
    rel();
  });

  test('410 na entrada do par marca encerrado e não fica tentando', async () => {
    encerrado = true;
    const rel = useSessions.getState().retain();
    for (let i = 0; i < 4; i++) await settle();
    expect(useServers.getState().servers.find((s) => s.ephemeral)?.inviteEnded).toBe(true);
    expect(created.filter((e) => e.url.startsWith(CASA))).toHaveLength(0);
    rel();
  });
});

describe('warm resume especulativo e snapshot de boot', () => {
  test('socket meio aberto no warm resume recupera pela segunda sonda com Connection: close sem piscar erro', async () => {
    vi.useFakeTimers();
    const initial = [{ name: 's1', state: 'idle' }];
    fetchMock.mockResolvedValueOnce(response(initial));
    const rel = useSessions.getState().retain();
    await settle();
    expect(useSessions.getState().rows.map((r) => r.name)).toEqual(['s1']);

    useSessions.getState().setForeground(false);

    const hung = Promise.withResolvers<Response>();
    const fresh = Promise.withResolvers<Response>();
    fetchMock.mockReturnValueOnce(hung.promise).mockReturnValueOnce(fresh.promise);

    useSessions.getState().setForeground(true);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(useSessions.getState().byServer[0].error).toBeNull();
    expect(useSessions.getState().rows.map((r) => r.name)).toEqual(['s1']);

    await vi.advanceTimersByTimeAsync(600);
    await settle();
    expect(fetchMock).toHaveBeenCalledTimes(3);
    const secondInit = fetchMock.mock.calls[2][1] as RequestInit;
    expect(secondInit.headers).toMatchObject({ Connection: 'close', 'Cache-Control': 'no-cache' });

    fresh.resolve(response([{ name: 's1', state: 'idle' }, { name: 's2', state: 'working' }]));
    await settle();

    expect((fetchMock.mock.calls[1][1] as RequestInit).signal?.aborted).toBe(true);
    expect(useSessions.getState().byServer[0].error).toBeNull();
    expect(useSessions.getState().rows.map((r) => r.name).sort()).toEqual(['s1', 's2']);
    rel();
  });

  test('hidrata snapshot MMKV no Frame 0 com loaded=false e substitui quando a lista ao vivo chega', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_700_000_000_000);
    const server = { id: 'srv1', label: 'Casa', baseUrl: 'http://localhost:8765', token: 'tok' };
    saveBootSnapshot(
      prefs,
      [server],
      new Map([['srv1', { sessions: [{ name: 'cached-session', state: 'idle', last_activity: 50 }], error: null }]]),
      1_700_000_000_000,
    );
    useServers.setState({ servers: [], activeId: null, ready: false });
    _resetSessionsForTests({ reloadSnapshot: true });

    expect(useSessions.getState().rows.map((r) => r.name)).toEqual(['cached-session']);
    expect(useSessions.getState().byServer[0].loaded).toBe(false);
    expect(useSessions.getState().loading).toBe(false);

    const live = Promise.withResolvers<Response>();
    fetchMock.mockReturnValueOnce(live.promise);
    const rel = useSessions.getState().retain();
    await settle();
    // Ainda antes de SecureStore resolver: mantém o snapshot visível sem apagar para tela vazia.
    expect(useSessions.getState().rows.map((r) => r.name)).toEqual(['cached-session']);

    // SecureStore resolveu, mas rede ainda está em voo: snapshot continua visível com loaded=false.
    useServers.setState({ servers: [server], activeId: server.id, ready: true });
    await settle();
    expect(useSessions.getState().rows.map((r) => r.name)).toEqual(['cached-session']);
    expect(useSessions.getState().byServer[0].loaded).toBe(false);

    // Resposta ao vivo chegou: substitui snapshot, marca loaded=true e atualiza o MMKV na pausa.
    live.resolve(response([{ name: 'live-session', state: 'working', last_activity: 100 }]));
    await settle();
    expect(useSessions.getState().rows.map((r) => r.name)).toEqual(['live-session']);
    expect(useSessions.getState().byServer[0].loaded).toBe(true);

    useSessions.getState().setForeground(false);
    expect(prefs.getString(BOOT_SNAPSHOT_KEY)).toContain('live-session');
    rel();
  });

  test('limpa snapshot quando ready=true e não há servidores salvos', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_700_000_000_000);
    const server = { id: 'srv1', label: 'Casa', baseUrl: 'http://10.0.0.1:8765', token: 'tok' };
    saveBootSnapshot(
      prefs,
      [server],
      new Map([['srv1', { sessions: [{ name: 'old', state: 'idle' }], error: null }]]),
      1_700_000_000_000,
    );
    useServers.setState({ servers: [], activeId: null, ready: false });
    _resetSessionsForTests({ reloadSnapshot: true });
    expect(useSessions.getState().rows).toHaveLength(1);

    const rel = useSessions.getState().retain();
    useServers.setState({ servers: [], activeId: null, ready: true });
    await settle();

    expect(useSessions.getState().rows).toEqual([]);
    expect(prefs.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();
    rel();
  });

  test('401 ou remoção de servidor limpa imediatamente o snapshot dele no MMKV', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_700_000_000_000);
    fetchMock.mockResolvedValueOnce(response([{ name: 'secreta', state: 'idle', last_activity: 100 }]));
    const rel = useSessions.getState().retain();
    await settle();
    useSessions.getState().setForeground(false);
    expect(prefs.getString(BOOT_SNAPSHOT_KEY)).toContain('secreta');

    // Servidor removido: snapshot precisa sumir na hora.
    useServers.setState({ servers: [], activeId: null, ready: true });
    await settle();
    expect(prefs.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();

    // 403 em servidor cadastrado: snapshot dele também é limpo na hora.
    const s = { id: 'srv1', label: 'srv1', baseUrl: 'http://localhost:8765', token: 'tok' };
    saveBootSnapshot(prefs, [s], new Map([['srv1', { sessions: [{ name: 'antiga', state: 'idle' }], error: null }]]), 1_700_000_000_000);
    useServers.setState({ servers: [s], activeId: s.id, ready: true });
    fetchMock.mockResolvedValueOnce(response({ detail: 'forbidden' }, 403));
    useSessions.getState().setForeground(true);
    await settle();
    expect(prefs.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();
    rel();
  });

  test('gravação parcial com 2 servidores preserva o snapshot do servidor que ainda não respondeu', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_700_000_000_000);
    const s1 = { id: 'srv1', label: 'LAN', baseUrl: 'http://localhost:8765', token: 'tok1' };
    const s2 = { id: 'srv2', label: 'Remota', baseUrl: 'http://localhost:8766', token: 'tok2' };
    saveBootSnapshot(
      prefs,
      [s1, s2],
      new Map([
        ['srv1', { sessions: [{ name: 'lan-old', state: 'idle' }], error: null }],
        ['srv2', { sessions: [{ name: 'remota-cache', state: 'idle' }], error: null }],
      ]),
      1_700_000_000_000,
    );
    useServers.setState({ servers: [s1, s2], activeId: s1.id, ready: true });
    _resetSessionsForTests({ reloadSnapshot: true });

    const slow = Promise.withResolvers<Response>();
    fetchMock.mockImplementation((url: string) => {
      if (url.includes(':8765/api/sessions')) return Promise.resolve(response([{ name: 'lan-live', state: 'working' }]));
      return slow.promise;
    });

    const rel = useSessions.getState().retain();
    await settle();
    // Pausa antes de srv2 responder: flush do snapshot deve manter lan-live E remota-cache.
    useSessions.getState().setForeground(false);
    const saved = prefs.getString(BOOT_SNAPSHOT_KEY);
    expect(saved).toContain('lan-live');
    expect(saved).toContain('remota-cache');
    rel();
  });

  test('200 OK com corpo não-JSON em readProbe classifica como erro de servidor e não offline', async () => {
    fetchMock.mockResolvedValueOnce({
      ok: true,
      status: 200,
      json: async () => { throw new SyntaxError('Unexpected token <'); },
    } as unknown as Response);
    const rel = useSessions.getState().retain();
    await settle();
    expect(useSessions.getState().byServer[0].error).toBe(m.sessao_erro_servidor());
    rel();
  });

  test('warm resume com >1 servidor coalesciona recompute e solta assim que todos respondem', async () => {
    vi.useFakeTimers();
    const s1 = { id: 'srv1', label: 'srv1', baseUrl: 'http://localhost:8765', token: 'tok1' };
    const s2 = { id: 'srv2', label: 'srv2', baseUrl: 'http://localhost:8766', token: 'tok2' };
    useServers.setState({ servers: [s1, s2], activeId: s1.id, ready: true });

    const rel = useSessions.getState().retain();
    await settle();

    useSessions.getState().setForeground(false);
    const d1 = Promise.withResolvers<Response>();
    const d2 = Promise.withResolvers<Response>();
    fetchMock.mockImplementation((url: string) => {
      if (url.includes(':8765/api/sessions')) return d1.promise;
      if (url.includes(':8766/api/sessions')) return d2.promise;
      return Promise.resolve(response([]));
    });

    const notifications: string[][] = [];
    const unsub = useSessions.subscribe((state) => {
      notifications.push(state.rows.map((r) => `${r.serverId}:${r.name}`));
    });

    useSessions.getState().setForeground(true);
    // Descarta a publicação inicial síncrona do connect().
    notifications.length = 0;

    // Primeiro servidor responde: fica coalescido aguardando o segundo.
    d1.resolve(response([{ name: 's1-fresh', state: 'working' }]));
    await settle();
    expect(notifications).toHaveLength(0);

    // Segundo servidor responde dentro da janela: libera imediatamente em uma única publicação com ambos.
    d2.resolve(response([{ name: 's2-fresh', state: 'idle' }]));
    await settle();
    expect(notifications).toHaveLength(1);
    expect(notifications[0]).toEqual(['srv1:s1-fresh', 'srv2:s2-fresh']);

    unsub();
    rel();
  });

  test('warm resume com >1 servidor libera ao vencer a janela quando um servidor atrasa', async () => {
    vi.useFakeTimers();
    const s1 = { id: 'srv1', label: 'srv1', baseUrl: 'http://localhost:8765', token: 'tok1' };
    const s2 = { id: 'srv2', label: 'srv2', baseUrl: 'http://localhost:8766', token: 'tok2' };
    useServers.setState({ servers: [s1, s2], activeId: s1.id, ready: true });

    const rel = useSessions.getState().retain();
    await settle();

    useSessions.getState().setForeground(false);
    const d1 = Promise.withResolvers<Response>();
    const d2 = Promise.withResolvers<Response>();
    fetchMock.mockImplementation((url: string) => {
      if (url.includes(':8765/api/sessions')) return d1.promise;
      if (url.includes(':8766/api/sessions')) return d2.promise;
      return Promise.resolve(response([]));
    });

    const notifications: string[][] = [];
    const unsub = useSessions.subscribe((state) => {
      notifications.push(state.rows.map((r) => `${r.serverId}:${r.name}`));
    });

    useSessions.getState().setForeground(true);
    notifications.length = 0;

    d1.resolve(response([{ name: 's1-fast', state: 'working' }]));
    await settle();
    expect(notifications).toHaveLength(0);

    vi.advanceTimersByTime(WARM_RESUME_COALESCE_MS - 1);
    expect(notifications).toHaveLength(0);

    vi.advanceTimersByTime(1);
    expect(notifications).toHaveLength(1);
    expect(notifications[0]).toContain('srv1:s1-fast');

    // Quando o servidor lento responde depois da janela, atualiza imediatamente.
    d2.resolve(response([{ name: 's2-slow', state: 'idle' }]));
    await settle();
    expect(notifications).toHaveLength(2);
    expect(notifications[1]).toEqual(['srv1:s1-fast', 'srv2:s2-slow']);

    unsub();
    rel();
  });
});
