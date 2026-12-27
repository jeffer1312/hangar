import { describe, test, expect, vi, beforeEach } from 'vitest';

const vault = vi.hoisted(() => new Map<string, string>());
const diag = vi.hoisted(() => vi.fn());
const probe = vi.hoisted(() => vi.fn());
vi.mock('@hangar/core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@hangar/core')>()),
  registrarDiag: diag,
}));
vi.mock('@hangar/core/src/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@hangar/core/src/api')>()),
  probeServerResponse: probe,
}));
vi.mock('expo-secure-store', () => ({
  getItemAsync: vi.fn(),
  setItemAsync: vi.fn(),
  deleteItemAsync: vi.fn(),
}));

import * as SecureStore from 'expo-secure-store';
import { _resetServersForTests, ownServers, useServers } from './servers';
import { DEMO_BASE_URL, DEMO_TOKEN } from '../net/demo';

beforeEach(() => {
  _resetServersForTests();
  vault.clear();
  diag.mockClear();
  probe.mockReset().mockImplementation(async () => new Response(JSON.stringify({ identificador: '', lan_url: '' })));
  vi.mocked(SecureStore.getItemAsync).mockReset().mockImplementation(async (k) => vault.get(k) ?? null);
  vi.mocked(SecureStore.setItemAsync).mockReset().mockImplementation(async (k, v) => { vault.set(k, v); });
  vi.mocked(SecureStore.deleteItemAsync).mockReset().mockImplementation(async (k) => { vault.delete(k); });
});

const settle = () => new Promise<void>((resolve) => setImmediate(resolve));

const SAVED_SERVER = {
  id: 'saved', label: 'Servidor salvo', baseUrl: 'http://10.0.0.2:8765', token: 'saved-token',
  disabled: false, invite: false, inviteEnded: false, removed: false, ephemeral: false,
  lan: { url: 'http://192.168.0.2:8765', id: 'saved-machine' },
};
const SAVED = { servers: [SAVED_SERVER], activeId: SAVED_SERVER.id };
const VAULT_KEY = 'cp_servers_v1';

test('trocar a identidade confirmada descarta a alternativa ligada ao identificador anterior', async () => {
  const saved = { ...SAVED_SERVER, remote: { id: 'saved-machine', url: 'https://saved.tail.ts.net' } };
  vault.set(VAULT_KEY, JSON.stringify({ servers: [saved], activeId: saved.id }));
  await useServers.getState().load();

  useServers.getState().rememberLan(saved.id, { id: 'renamed-machine', url: saved.lan.url });

  expect(useServers.getState().servers[0].remote).toBeUndefined();
});

test('guarda a alternativa remota confirmada e ignora a resposta de uma credencial antiga', async () => {
  vault.set(VAULT_KEY, JSON.stringify(SAVED));
  await useServers.getState().load();
  const remote = { id: 'saved-machine', url: 'https://saved.tail.ts.net' };
  useServers.getState().rememberRemote(SAVED_SERVER.id, remote, SAVED_SERVER);
  await settle();
  expect(useServers.getState().servers[0].remote).toEqual(remote);
  expect(JSON.parse(vault.get(VAULT_KEY)!).servers[0].remote).toEqual(remote);

  useServers.getState().add({ baseUrl: SAVED_SERVER.baseUrl, token: 'new-token' });
  const late = { id: 'saved-machine', url: 'https://old-response.tail.ts.net' };
  useServers.getState().rememberRemote(SAVED_SERVER.id, late, SAVED_SERVER);
  await settle();
  expect(useServers.getState().servers[0].remote).toEqual(remote);
});

test('guarda a credencial de aparelho e a rota do Connect, e só a credencial atual decide', async () => {
  vault.set(VAULT_KEY, JSON.stringify(SAVED));
  await useServers.getState().load();
  const connect = { id: 'saved-machine', url: 'https://pc1.acme.hangar.dev.br' };
  const upgraded = { ...SAVED_SERVER, token: 'device-token', credential: 'device' as const, deviceId: 'dev1' };

  useServers.getState().rememberConnect(SAVED_SERVER.id, connect, SAVED_SERVER);
  useServers.getState().rememberDevice(SAVED_SERVER.id, upgraded, { ...SAVED_SERVER, token: 'stale-token' });
  expect(useServers.getState().servers[0].connect).toBeUndefined();
  expect(useServers.getState().servers[0].token).toBe(SAVED_SERVER.token);

  useServers.getState().rememberDevice(SAVED_SERVER.id, upgraded, SAVED_SERVER);
  useServers.getState().rememberConnect(SAVED_SERVER.id, connect, upgraded);
  await settle();
  await useServers.getState().load();

  expect(useServers.getState().vaultReadable).toBe(true);
  expect(useServers.getState().servers[0]).toMatchObject({ token: 'device-token', credential: 'device', deviceId: 'dev1', connect });
  useServers.getState().rememberLan(SAVED_SERVER.id, { id: 'renamed-machine', url: '' });
  expect(useServers.getState().servers[0].connect).toBeUndefined();
});

describe('401 com credencial de aparelho', () => {
  const connect = { id: 'saved-machine', url: 'https://pc1.acme.hangar.dev.br' };
  const device = { ...SAVED_SERVER, token: 'device-token', credential: 'device' as const, deviceId: 'dev1', connect };
  const upgraded = { ...device, ownerToken: 'owner-password' };
  const loadWith = async (server: typeof device) => {
    vault.set(VAULT_KEY, JSON.stringify({ servers: [server], activeId: server.id }));
    await useServers.getState().load();
  };
  const plain = (server: object) => ['credential', 'deviceId', 'connect', 'ownerToken'].filter((key) => key in server);

  test('volta à senha guardada, sem aviso, e a volta fica gravada', async () => {
    await loadWith(upgraded);
    useServers.getState().markInvalid(device.id, 'device-token');
    await settle();

    const [server] = useServers.getState().servers;
    expect(server).toMatchObject({ token: 'owner-password', connectOff: true, connectHost: 'pc1.acme.hangar.dev.br' });
    expect(plain(server)).toEqual([]);
    expect(useServers.getState().aviso).toBeNull();
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers[0]).toMatchObject({ token: 'owner-password', connectOff: true });
  });

  test('401 atrasado do token antigo não apaga a máquina que voltou à senha', async () => {
    await loadWith(upgraded);
    useServers.getState().markInvalid(device.id, 'device-token');
    useServers.getState().markInvalid(device.id, 'device-token');
    useServers.getState().markInvalid(device.id);
    expect(useServers.getState().servers).toHaveLength(1);
  });

  test('senha guardada também recusada desliga com aviso, sem apagar, e uma lista boa religa', async () => {
    await loadWith(upgraded);
    useServers.getState().markInvalid(device.id, 'device-token');
    useServers.getState().markInvalid(device.id, 'owner-password');

    expect(useServers.getState().servers).toHaveLength(1);
    expect(useServers.getState().servers[0]).toMatchObject({ disabled: true, connectOff: true, token: 'owner-password' });
    expect(useServers.getState().aviso).toEqual({ tipo: 'token', label: device.label });

    useServers.getState().reactivateDevice(device.id);
    expect(useServers.getState().servers[0].disabled).toBe(false);
  });

  test('401 de senha sem connectOff segue removendo como hoje', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    useServers.getState().markInvalid(SAVED_SERVER.id, SAVED_SERVER.token);
    expect(useServers.getState().servers).toHaveLength(0);
  });

  test('sem senha guardada fica desligada com aviso, nunca some, e uma lista boa a religa', async () => {
    await loadWith(device);
    useServers.getState().markInvalid(device.id, 'device-token');
    useServers.getState().markInvalid(device.id);

    expect(useServers.getState().servers[0]).toMatchObject({ disabled: true, token: 'device-token', credential: 'device' });
    expect(useServers.getState().aviso).toEqual({ tipo: 'token', label: device.label });

    useServers.getState().reactivateDevice(device.id);
    expect(useServers.getState().servers[0].disabled).toBe(false);
  });

  test('máquina ativa desligada passa o foco a outra que esteja ligada', async () => {
    const other = { ...SAVED_SERVER, id: 'other', baseUrl: 'http://10.0.0.3:8765' };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [device, other], activeId: device.id }));
    await useServers.getState().load();
    useServers.getState().markInvalid(device.id, 'device-token');
    expect(useServers.getState().activeId).toBe('other');
  });

  test('401 atrasado sem token depois de passar o foco não apaga a máquina que o recebeu', async () => {
    const other = { ...SAVED_SERVER, id: 'other', baseUrl: 'http://10.0.0.3:8765' };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [device, other], activeId: device.id }));
    await useServers.getState().load();

    useServers.getState().markInvalid(device.id, 'device-token');
    useServers.getState().markInvalid(useServers.getState().activeId!);

    expect(useServers.getState().servers.map((s) => s.id)).toEqual([device.id, 'other']);
    expect(useServers.getState().activeId).toBe('other');
  });

  test('o foco que recebeu a máquina ainda responde por um 401 com o próprio token', async () => {
    const other = { ...SAVED_SERVER, id: 'other', baseUrl: 'http://10.0.0.3:8765' };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [device, other], activeId: device.id }));
    await useServers.getState().load();

    useServers.getState().markInvalid(device.id, 'device-token');
    useServers.getState().markInvalid('other', other.token);

    expect(useServers.getState().servers.map((s) => s.id)).toEqual([device.id]);
  });

  test('reativar não mexe em máquina desligada por outro motivo', async () => {
    vault.set(VAULT_KEY, JSON.stringify({ servers: [{ ...SAVED_SERVER, disabled: true }], activeId: SAVED_SERVER.id }));
    await useServers.getState().load();
    useServers.getState().reactivateDevice(SAVED_SERVER.id);
    expect(useServers.getState().servers[0].disabled).toBe(true);
  });

  test.each([
    { name: 'de aparelho', saved: upgraded },
    { name: 'desligada', saved: { ...device, disabled: true } },
    { name: 'com connectOff', saved: { ...SAVED_SERVER, connectOff: true } },
    { name: 'desligada com connectOff', saved: { ...SAVED_SERVER, connectOff: true, disabled: true } },
  ])('salvar outra senha no mesmo endereço limpa o que era do token anterior: $name', async ({ saved }) => {
    vault.set(VAULT_KEY, JSON.stringify({ servers: [saved], activeId: saved.id }));
    await useServers.getState().load();

    const returned = useServers.getState().add({ baseUrl: saved.baseUrl, token: 'new-password' });
    const [stored] = useServers.getState().servers;

    for (const server of [returned, stored]) {
      expect(server.token).toBe('new-password');
      expect(plain(server)).toEqual([]);
      expect('connectOff' in server).toBe(false);
      expect(!!server.disabled).toBe(false);
    }
  });

  test('salvar o mesmo token não perde a credencial de aparelho', async () => {
    await loadWith(upgraded);
    useServers.getState().add({ baseUrl: upgraded.baseUrl, token: 'device-token' });
    expect(useServers.getState().servers[0]).toMatchObject({ credential: 'device', deviceId: 'dev1', ownerToken: 'owner-password' });
  });
});

const mutations = [
  () => useServers.getState().add({ baseUrl: 'http://10.0.0.3:8765', token: 'new-token' }),
  () => useServers.getState().remove(SAVED_SERVER.id),
  () => useServers.getState().setActive(SAVED_SERVER.id),
  () => useServers.getState().rememberLan(useServers.getState().servers[0].id, { url: '', id: '' }),
];

describe('proteção do cofre', () => {
  test.each([
    ['leitura rejeitada', JSON.stringify(SAVED), true],
    ['JSON incompleto', '{', false],
    ['texto vazio', '', false],
    ['JSON nulo', 'null', false],
    ['lista no lugar do objeto', '[]', false],
    ['servers ausente', '{"activeId":null}', false],
    ['servers não é array', '{"servers":{},"activeId":null}', false],
    ['activeId inválido', JSON.stringify({ ...SAVED, activeId: 3 }), false],
    ['activeId ausente', JSON.stringify({ servers: [] }), false],
  ] as const)('%s conserva estado e bloqueia todas as escritas mesmo após limpar aviso', async (_name, raw, rejected) => {
    await SecureStore.setItemAsync(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    await SecureStore.setItemAsync(VAULT_KEY, raw);
    vi.mocked(SecureStore.setItemAsync).mockClear();
    if (rejected) vi.mocked(SecureStore.getItemAsync)
      .mockRejectedValueOnce(new Error('cofre indisponível'))
      .mockRejectedValueOnce(new Error('cofre indisponível'));

    await useServers.getState().load();

    expect(useServers.getState()).toMatchObject({
      ...SAVED, ready: true, vaultReadable: false, aviso: { tipo: 'vault_unread' },
    });
    for (const [index, mutate] of mutations.entries()) {
      useServers.getState().limparAviso();
      mutate();
      await settle();
      expect(useServers.getState().aviso).toEqual(index < 3 ? { tipo: 'vault_unread' } : null);
      expect(useServers.getState().vaultReadable).toBe(false);
      expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
      expect(SecureStore.deleteItemAsync).not.toHaveBeenCalled();
      expect(vault.get(VAULT_KEY)).toBe(raw);
    }
  });

  const NOTE = { id: 'note', label: 'Notebook', baseUrl: 'http://10.0.0.9:8765', token: 'note-secret' };
  test.each([
    ['máquina nula', null, '?'],
    ['token ausente', { ...NOTE, token: undefined }, 'token'],
    ['id inválido', { ...NOTE, id: 3 }, 'id'],
    ['label inválido', { ...NOTE, label: null }, 'label'],
    ['baseUrl inválida', { ...NOTE, baseUrl: false }, 'baseUrl'],
    ...['disabled', 'invite', 'inviteEnded', 'removed', 'ephemeral', 'connectOff'].map((field) => [`${field} inválido`, { ...NOTE, [field]: 'false' }, field] as const),
    ['lan nula', { ...NOTE, lan: null }, 'lan'],
    ['lan sem URL', { ...NOTE, lan: { id: 'machine' } }, 'lan'],
    ['lan sem id', { ...NOTE, lan: { url: '' } }, 'lan'],
  ] as const)('%s tira só essa máquina, avisa qual e a devolve igual ao cofre', async (_name, raw, field) => {
    const kept = JSON.parse(JSON.stringify(raw)) as unknown;
    vault.set(VAULT_KEY, JSON.stringify({ servers: [raw, SAVED_SERVER], activeId: 'note' }));
    await useServers.getState().load();

    expect(useServers.getState()).toMatchObject({ servers: [SAVED_SERVER], activeId: SAVED_SERVER.id, vaultReadable: true });
    expect(takeWarnings()).toEqual([{ tipo: 'server_unread', field, label: expect.any(String) }]);
    expect(JSON.stringify(diag.mock.calls)).not.toContain('note-secret');

    const added = useServers.getState().add({ baseUrl: 'http://10.0.0.3:8765', token: 'new-token', label: 'nova' });
    await settle();
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: [SAVED_SERVER, added, kept], activeId: added.id });
    await useServers.getState().load();
    expect(takeWarnings()).toEqual([]);
  });

  test('máquina ilegível só sai do cofre quando a adicionada no mesmo endereço responde', async () => {
    const broken = { ...NOTE, token: 7 };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [SAVED_SERVER, broken], activeId: SAVED_SERVER.id }));
    await useServers.getState().load();
    const added = useServers.getState().add({ baseUrl: `${NOTE.baseUrl}/`, token: 'fresh', label: 'Notebook' });
    await settle();
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers).toEqual([SAVED_SERVER, added, broken]);
    useServers.getState().confirmAdded(added.id);
    await settle();
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers).toEqual([SAVED_SERVER, added]);
  });

  test('adição que falha e é desfeita deixa a máquina ilegível no cofre', async () => {
    const broken = { ...NOTE, token: 7 };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [SAVED_SERVER, broken], activeId: SAVED_SERVER.id }));
    await useServers.getState().load();
    const added = useServers.getState().add({ baseUrl: NOTE.baseUrl, token: 'wrong', label: 'Notebook' });
    await settle();
    useServers.getState().remove(added.id);
    await settle();
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: [SAVED_SERVER, broken], activeId: SAVED_SERVER.id });
  });

  test('convite no mesmo endereço não tira do cofre a máquina ilegível', async () => {
    const broken = { ...NOTE, token: 7 };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [SAVED_SERVER, broken], activeId: SAVED_SERVER.id }));
    await useServers.getState().load();
    const invite = useServers.getState().addInvite({ address: NOTE.baseUrl, token: 'guest', owner: 'Ana', session: 's1' }, false);
    useServers.getState().confirmAdded(invite.id);
    await settle();
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers).toContainEqual(broken);
  });

  test('cofre que não respondeu é lido de novo sozinho, com espera crescente até um minuto', async () => {
    vi.useFakeTimers();
    try {
      vault.set(VAULT_KEY, JSON.stringify(SAVED));
      vi.mocked(SecureStore.getItemAsync).mockRejectedValue(new Error('bloqueado'));
      await useServers.getState().load();
      let reads = 1;
      for (const delay of [2_000, 5_000, 15_000, 30_000, 60_000, 60_000]) {
        await vi.advanceTimersByTimeAsync(delay - 1);
        expect(SecureStore.getItemAsync).toHaveBeenCalledTimes(reads);
        await vi.advanceTimersByTimeAsync(1);
        expect(SecureStore.getItemAsync).toHaveBeenCalledTimes(++reads);
      }
      expect(takeWarnings()).toEqual([{ tipo: 'vault_unread' }]);
      expect(diag).toHaveBeenCalledTimes(1);
      vi.mocked(SecureStore.getItemAsync).mockImplementation(async (k) => vault.get(k) ?? null);
      await vi.advanceTimersByTimeAsync(60_000);
      expect(useServers.getState()).toMatchObject({ ...SAVED, vaultReadable: true });
      expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
    } finally { vi.useRealTimers(); }
  });

  test('add antes da primeira leitura sobrevive, junta o salvo e deduplica load em voo', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    const added = useServers.getState().add({ baseUrl: 'http://10.0.0.4:8765', token: 'memory-token' });
    const loading = useServers.getState().load();
    const again = useServers.getState().load();
    await settle();
    expect(SecureStore.getItemAsync).toHaveBeenCalledTimes(1);
    expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(SAVED));

    read.resolve(JSON.stringify(SAVED));
    await Promise.all([loading, again]);
    expect(useServers.getState()).toMatchObject({
      servers: [SAVED_SERVER, added], activeId: added.id, ready: true, vaultReadable: true, aviso: null,
    });
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: [SAVED_SERVER, added], activeId: added.id });
  });

  test('cofre ausente libera escrita e guarda o servidor com seu token', async () => {
    await useServers.getState().load();
    expect(useServers.getState()).toMatchObject({ servers: [], activeId: null, vaultReadable: true, aviso: null });

    const added = useServers.getState().add({ baseUrl: 'http://10.0.0.2:8765', token: 'new-token' });
    expect(SecureStore.setItemAsync).toHaveBeenCalledTimes(1);
    expect(JSON.parse((await SecureStore.getItemAsync(VAULT_KEY))!)).toEqual({ servers: [added], activeId: added.id });
  });

  test('primeiro add após falha temporária relê o cofre e junta salvo com novo', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado'));
    await useServers.getState().load();
    useServers.getState().limparAviso();
    const added = useServers.getState().add({ baseUrl: 'http://10.0.0.3:8765', token: 'memory-token', label: 'fixture-memory' });
    await settle();

    expect(SecureStore.getItemAsync).toHaveBeenCalledTimes(2);
    expect(useServers.getState()).toMatchObject({
      servers: [SAVED_SERVER, added], activeId: added.id, vaultReadable: true, aviso: null,
    });
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: [SAVED_SERVER, added], activeId: added.id });
  });

  test('falha persistente não repete leitura nem aviso a cada rememberLan', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    vi.mocked(SecureStore.getItemAsync).mockRejectedValue(new Error('bloqueado'));
    await useServers.getState().load();
    expect(useServers.getState().aviso).toEqual({ tipo: 'vault_unread' });
    useServers.getState().limparAviso();
    const added = useServers.getState().add({ baseUrl: 'http://10.0.0.3:8765', token: 'memory-token' });
    await settle();
    expect(takeWarnings()).toEqual([{ tipo: 'vault_unread' }]);
    for (let i = 0; i < 10; i++) {
      useServers.getState().rememberLan(added.id, { url: '', id: '' });
      await settle();
      expect(useServers.getState().aviso).toBeNull();
    }
    expect(SecureStore.getItemAsync).toHaveBeenCalledTimes(2);
    expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
    expect(SecureStore.deleteItemAsync).not.toHaveBeenCalled();
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(SAVED));
    expect(useServers.getState().vaultReadable).toBe(false);
  });

  test.each(['add', 'remove', 'setActive'] as const)('%s manual reavisa após dispensar a mesma falha', async (action) => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    vi.mocked(SecureStore.getItemAsync).mockRejectedValue(new Error('bloqueado'));
    await useServers.getState().load();
    useServers.getState().limparAviso();
    const mutate = mutations[['add', 'remove', 'setActive'].indexOf(action)];
    mutate();
    await settle();
    expect(takeWarnings()).toEqual([{ tipo: 'vault_unread' }]);
    mutate();
    mutate();
    await settle();
    expect(takeWarnings()).toEqual([{ tipo: 'vault_unread' }]);
    expect(SecureStore.getItemAsync).toHaveBeenCalledTimes(3);
    expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(SAVED));
  });

  test('load ilegível reavisa após dispensar e não duplica aviso ainda na fila', async () => {
    vault.set(VAULT_KEY, '{');
    await useServers.getState().load();
    expect(takeWarnings()).toEqual([{ tipo: 'vault_unread' }]);
    await useServers.getState().load();
    await useServers.getState().load();
    expect(takeWarnings()).toEqual([{ tipo: 'vault_unread' }]);
  });

  test('rememberLan em releitura automática não repete aviso já dispensado', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    vi.mocked(SecureStore.getItemAsync).mockRejectedValue(new Error('bloqueado'));
    await useServers.getState().load();
    useServers.getState().limparAviso();
    for (let i = 0; i < 10; i++) {
      useServers.getState().rememberLan(SAVED_SERVER.id, { url: '', id: '' });
      await settle();
    }
    expect(takeWarnings()).toEqual([]);
    expect(SecureStore.getItemAsync).toHaveBeenCalledTimes(3);
    expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
  });

  test('ação manual durante releitura automática só avisa se a releitura falhar', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado'));
    await useServers.getState().load();
    useServers.getState().limparAviso();
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    useServers.getState().rememberLan(SAVED_SERVER.id, { url: '', id: '' });
    useServers.getState().setActive(SAVED_SERVER.id);
    expect(useServers.getState().aviso).toBeNull();
    read.reject(new Error('bloqueado'));
    await settle();
    expect(takeWarnings()).toEqual([{ tipo: 'vault_unread' }]);
  });

  test('load público recupera no retorno ao primeiro plano e reavisa apenas uma falha nova', async () => {
    vault.set(VAULT_KEY, '{');
    await useServers.getState().load();
    const added = useServers.getState().add({ baseUrl: 'http://10.0.0.3:8765', token: 'memory-token' });
    await settle();
    useServers.getState().limparAviso();
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    expect(useServers.getState()).toMatchObject({
      servers: [SAVED_SERVER, added], activeId: added.id, vaultReadable: true, aviso: null,
    });
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: [SAVED_SERVER, added], activeId: added.id });
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado novamente'));
    await useServers.getState().load();
    expect(useServers.getState().aviso).toEqual({ tipo: 'vault_unread' });
    expect(useServers.getState().vaultReadable).toBe(false);
  });

  test('vários adds durante load mantêm tokens novos e o ID salvo para a mesma base', async () => {
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    const loading = useServers.getState().load();
    const updated = useServers.getState().add({ baseUrl: `${SAVED_SERVER.baseUrl}/`, token: 'fresh-token', label: 'não substituir' });
    const added = useServers.getState().add({ baseUrl: 'http://10.0.0.3:8765', token: 'b' });
    const third = useServers.getState().add({ baseUrl: 'http://10.0.0.4:8765', token: 'c' });
    useServers.getState().add({ baseUrl: SAVED_SERVER.baseUrl, token: 'latest-token' });
    useServers.getState().rememberLan(updated.id, { url: '', id: 'new-lan' });
    useServers.getState().setActive(updated.id);
    read.resolve(JSON.stringify(SAVED));
    await loading;

    const expected = { servers: [{ ...SAVED_SERVER, token: 'latest-token', lan: { url: '', id: 'new-lan' } }, added, third], activeId: SAVED_SERVER.id };
    expect(new Set([updated.id, added.id, third.id]).size).toBe(3);
    expect(useServers.getState()).toMatchObject({ ...expected, vaultReadable: true });
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(expected);
  });

  test('remove, ativa e LAN pendentes são reaplicados sem perder máquinas desconhecidas', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado'));
    await useServers.getState().load();
    const other = { ...SAVED_SERVER, id: 'other', baseUrl: 'http://10.0.0.5:8765', token: 'other-token' };
    const unseen = { ...SAVED_SERVER, id: 'unseen', baseUrl: 'http://10.0.0.6:8765', token: 'unseen-token' };
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    useServers.getState().remove(SAVED_SERVER.id);
    useServers.getState().rememberLan(other.id, { url: '', id: 'updated-machine' });
    useServers.getState().setActive(other.id);
    read.resolve(JSON.stringify({ servers: [SAVED_SERVER, other, unseen], activeId: SAVED_SERVER.id }));
    await useServers.getState().load();

    const expected = { servers: [{ ...other, lan: { url: '', id: 'updated-machine' } }, unseen], activeId: other.id };
    expect(useServers.getState()).toMatchObject(expected);
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(expected);
  });

  test('remover add com ID provisório remove também a base descoberta no cofre', async () => {
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    const loading = useServers.getState().load();
    const added = useServers.getState().add({ baseUrl: SAVED_SERVER.baseUrl, token: 'fresh' });
    useServers.getState().remove(added.id);
    read.resolve(JSON.stringify(SAVED));
    await loading;
    expect(useServers.getState()).toMatchObject({ servers: [], activeId: null });
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: [], activeId: null });
  });

  test('gravação da recuperação nunca termina por cima de alterações posteriores', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado'));
    await useServers.getState().load();
    const write = Promise.withResolvers<void>();
    vi.mocked(SecureStore.setItemAsync).mockImplementationOnce(async (key, raw) => {
      await write.promise;
      vault.set(key, raw);
    });
    useServers.getState().add({ baseUrl: 'http://10.0.0.3:8765', token: 'first' });
    await settle();
    const last = useServers.getState().add({ baseUrl: 'http://10.0.0.4:8765', token: 'last' });
    write.resolve();
    await settle();
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: useServers.getState().servers, activeId: last.id });
    expect(useServers.getState().servers).toHaveLength(3);
  });
});

function takeWarnings() {
  const warnings = [];
  while (useServers.getState().aviso) {
    warnings.push(useServers.getState().aviso);
    useServers.getState().limparAviso();
  }
  return warnings;
}

describe('avisos independentes', () => {
  test.each(['add', 'remove', 'setActive'] as const)('%s manual reavisa persistência e não duplica aviso atual', async (action) => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    vi.mocked(SecureStore.setItemAsync).mockRejectedValue(new Error('disco cheio'));
    useServers.getState().setActive(SAVED_SERVER.id);
    await settle();
    useServers.getState().limparAviso();
    const mutate = mutations[['add', 'remove', 'setActive'].indexOf(action)];
    mutate();
    mutate();
    await settle();
    expect(takeWarnings()).toEqual([{ tipo: 'persistencia' }]);
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(SAVED));
  });

  test('persistência automática avisa só na primeira falha da fase, sucesso libera novo aviso', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    vi.mocked(SecureStore.setItemAsync).mockRejectedValue(new Error('disco cheio'));
    useServers.getState().rememberLan(SAVED_SERVER.id, { url: '', id: '' });
    await settle();
    expect(takeWarnings()).toEqual([{ tipo: 'persistencia' }]);
    for (let i = 0; i < 10; i++) {
      useServers.getState().rememberLan(SAVED_SERVER.id, { url: '', id: '' });
      await settle();
    }
    expect(takeWarnings()).toEqual([]);
    vi.mocked(SecureStore.setItemAsync).mockResolvedValueOnce();
    useServers.getState().rememberLan(SAVED_SERVER.id, { url: '', id: '' });
    await settle();
    useServers.getState().rememberLan(SAVED_SERVER.id, { url: '', id: '' });
    await settle();
    expect(takeWarnings()).toEqual([{ tipo: 'persistencia' }]);
  });

  test('recuperação com escrita recusada conserva intenção manual e fila de todos os motivos', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    vi.mocked(SecureStore.setItemAsync).mockRejectedValue(new Error('disco cheio'));
    useServers.getState().setActive(SAVED_SERVER.id);
    await settle();
    useServers.getState().limparAviso();
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado'));
    await useServers.getState().load();
    useServers.getState().markInvalid(SAVED_SERVER.id);
    await settle();
    expect(takeWarnings()).toEqual([
      { tipo: 'token', label: SAVED_SERVER.label }, { tipo: 'persistencia' },
    ]);
    expect(useServers.getState()).toMatchObject({ vaultReadable: true, servers: [] });
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(SAVED));
    vi.mocked(SecureStore.getItemAsync).mockRejectedValue(new Error('bloqueado'));
    await useServers.getState().load();
    useServers.getState().markInvalid('another');
    await settle();
    useServers.getState().setActive('another');
    expect(takeWarnings()).toEqual([{ tipo: 'vault_unread' }, { tipo: 'token', label: '' }]);
  });

  test.each([true, false])('token e leitura recusada coexistem, token primeiro: %s', async (tokenFirst) => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise).mockRejectedValue(new Error('bloqueado'));
    const loading = useServers.getState().load();
    if (tokenFirst) useServers.getState().markInvalid(SAVED_SERVER.id);
    read.reject(new Error('bloqueado'));
    await loading;
    if (!tokenFirst) useServers.getState().markInvalid(SAVED_SERVER.id);
    await settle();
    const token = { tipo: 'token', label: SAVED_SERVER.label };
    const unread = { tipo: 'vault_unread' };
    expect(takeWarnings()).toEqual(tokenFirst ? [token, unread] : [unread, token]);
    expect(useServers.getState().vaultReadable).toBe(false);
    expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
  });

  test('leitura válida apaga só aviso do cofre, não o token pendente', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado'));
    await useServers.getState().load();
    useServers.getState().markInvalid(SAVED_SERVER.id);
    await useServers.getState().load();
    expect(takeWarnings()).toEqual([{ tipo: 'token', label: SAVED_SERVER.label }]);
    expect(useServers.getState().servers).toEqual([]);
  });

  test.each([true, false])('token e persistência recusada coexistem, token primeiro: %s', async (tokenFirst) => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    const write = Promise.withResolvers<void>();
    vi.mocked(SecureStore.setItemAsync).mockReturnValueOnce(write.promise).mockRejectedValue(new Error('disco cheio'));
    useServers.getState().setActive(SAVED_SERVER.id);
    if (tokenFirst) useServers.getState().markInvalid(SAVED_SERVER.id);
    write.reject(new Error('disco cheio'));
    await settle();
    if (!tokenFirst) useServers.getState().markInvalid(SAVED_SERVER.id);
    await settle();
    const token = { tipo: 'token', label: SAVED_SERVER.label };
    const failed = { tipo: 'persistencia' };
    expect(takeWarnings()).toEqual(tokenFirst ? [token, failed] : [failed, token]);
    useServers.getState().setActive(SAVED_SERVER.id);
    await settle();
    expect(takeWarnings()).toEqual([failed]);
    vi.mocked(SecureStore.setItemAsync).mockImplementationOnce(async (key, raw) => { vault.set(key, raw); });
    useServers.getState().setActive(SAVED_SERVER.id);
    await settle();
    useServers.getState().setActive(SAVED_SERVER.id);
    await settle();
    expect(takeWarnings()).toEqual([failed]);
  });
});

describe('diário seguro do cofre', () => {
  test.each([
    ['read', 'servers_vault_read_failed', 'vault_error'],
    ['parse', 'servers_vault_corrupt', 'SyntaxError'],
    ['schema', 'servers_vault_corrupt', 'vault_error'],
    ['write', 'servers_vault_write_failed', 'vault_error'],
  ] as const)('%s registra etapa, código e tipo, nunca o segredo', async (stage, code, errorType) => {
    const secret = 'token-ultrassecreto-NAO-REGISTRAR';
    const error = new Error(`SecureStore recusou ${secret}`);
    error.name = secret;
    vault.set(VAULT_KEY, JSON.stringify({ ...SAVED, servers: [{ ...SAVED_SERVER, token: secret }] }));
    if (stage === 'read') vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(error);
    if (stage === 'parse') vault.set(VAULT_KEY, `{"token":"${secret}"`);
    if (stage === 'schema') vault.set(VAULT_KEY, JSON.stringify({ token: secret }));
    await useServers.getState().load();
    if (stage === 'write') {
      vi.mocked(SecureStore.setItemAsync).mockRejectedValueOnce(error);
      useServers.getState().setActive(SAVED_SERVER.id);
      await settle();
    }
    expect(diag).toHaveBeenCalledExactlyOnceWith({
      evento: 'servidores.cofre_falhou', nivel: 'erro', tela: 'servidores',
      codigo: code, operacao: stage, detalhe: errorType,
    });
    expect(JSON.stringify(diag.mock.calls)).not.toContain(secret);
    expect(JSON.stringify(diag.mock.calls)).not.toContain(SAVED_SERVER.baseUrl);
    expect(useServers.getState().aviso).toEqual({ tipo: stage === 'write' ? 'persistencia' : 'vault_unread' });
  });
});

describe('label no add', () => {
  test('sem nome explícito usa rótulo neutro e persiste o identificador da máquina', async () => {
    await useServers.getState().load();
    const response = Promise.withResolvers<Response>();
    probe.mockReturnValueOnce(response.promise);
    const m = await import('@hangar/core/src/paraglide/messages');

    const added = useServers.getState().add({ baseUrl: 'http://10.0.2.2:8765', token: 'abc' });

    expect(added.label).toBe(m.native_settings_group_server());
    expect(useServers.getState().active()?.label).toBe(m.native_settings_group_server());
    await settle();
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers[0].label).toBe(m.native_settings_group_server());
    expect(probe).toHaveBeenCalledWith(expect.objectContaining({ baseUrl: added.baseUrl, token: 'abc' }), '/api/peers/identificador', expect.objectContaining({ signal: expect.any(AbortSignal) }));
    response.resolve(new Response(JSON.stringify({ identificador: 'machine-home', lan_url: '' })));
    await settle();
    expect(useServers.getState().active()?.label).toBe('machine-home');
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers[0].label).toBe('machine-home');
    expect(useServers.getState().aviso).toBeNull();
  });

  test('conserva o nome explícito em memória e no cofre', async () => {
    await useServers.getState().load();

    const added = useServers.getState().add({ baseUrl: 'http://10.0.2.2:8765', token: 'abc', label: 'Minha máquina' });

    expect(added.label).toBe('Minha máquina');
    expect(useServers.getState().active()?.label).toBe('Minha máquina');
    await settle();
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers[0].label).toBe('Minha máquina');
    expect(probe).not.toHaveBeenCalled();
  });

  test.each(['outro nome', 'mesmo rótulo neutro'])('resposta atrasada não substitui edição manual: %s', async (edit) => {
    await useServers.getState().load();
    const response = Promise.withResolvers<Response>();
    probe.mockReturnValueOnce(response.promise);
    const added = useServers.getState().add({ baseUrl: 'http://10.0.2.2:8765', token: 'abc' });
    await settle();
    const label = edit === 'outro nome' ? 'Meu notebook' : added.label;

    useServers.getState().update(added.id, { label });
    response.resolve(new Response(JSON.stringify({ identificador: 'stale-machine', lan_url: '' })));
    await settle();

    expect(useServers.getState().active()?.label).toBe(label);
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers[0].label).toBe(label);
  });

  test.each(['endereço', 'token', 'remover e recadastrar'])('resposta atrasada não alcança cadastro alterado: %s', async (edit) => {
    await useServers.getState().load();
    const response = Promise.withResolvers<Response>();
    probe.mockReturnValueOnce(response.promise);
    const added = useServers.getState().add({ baseUrl: 'http://10.0.2.2:8765', token: 'abc' });
    await settle();

    if (edit === 'endereço') useServers.getState().update(added.id, { baseUrl: 'http://10.0.2.3:8765' });
    if (edit === 'token') useServers.getState().add({ baseUrl: added.baseUrl, token: 'changed' });
    if (edit === 'remover e recadastrar') {
      useServers.getState().remove(added.id);
      useServers.getState().add({ baseUrl: added.baseUrl, token: 'new', label: 'Outra máquina' });
    }
    const expected = structuredClone(useServers.getState().servers);
    response.resolve(new Response(JSON.stringify({ identificador: 'stale-machine', lan_url: '' })));
    await settle();

    expect(useServers.getState().servers).toEqual(expected);
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers).toEqual(expected);
  });

  test('resposta durante releitura aguarda o cofre antes de persistir o identificador', async () => {
    await useServers.getState().load();
    const response = Promise.withResolvers<Response>();
    probe.mockReturnValueOnce(response.promise);
    const added = useServers.getState().add({ baseUrl: 'http://10.0.2.2:8765', token: 'abc' });
    await settle();
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    const loading = useServers.getState().load();

    response.resolve(new Response(JSON.stringify({ identificador: 'machine-home', lan_url: '' })));
    await settle();
    expect(useServers.getState().active()?.label).toBe(added.label);
    read.resolve(JSON.stringify({ servers: [added], activeId: added.id }));
    await loading;
    await settle();

    expect(useServers.getState().active()?.label).toBe('machine-home');
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers[0].label).toBe('machine-home');
  });

  test.each([false, true])('falha durante releitura aguarda o cofre e respeita edição manual: %s', async (edited) => {
    await useServers.getState().load();
    const response = Promise.withResolvers<Response>();
    probe.mockReturnValueOnce(response.promise);
    const added = useServers.getState().add({ baseUrl: 'http://10.0.2.2:8765', token: 'abc' });
    await settle();
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    const loading = useServers.getState().load();

    response.reject(new Error('identity-offline'));
    await settle();
    expect(useServers.getState().aviso).toBeNull();
    if (edited) useServers.getState().update(added.id, { label: 'Meu notebook' });
    read.resolve(JSON.stringify({ servers: [added], activeId: added.id }));
    await loading;
    await settle();

    expect(useServers.getState().active()?.label).toBe(edited ? 'Meu notebook' : added.label);
    expect(takeWarnings()).toEqual(edited ? [] : [{ tipo: 'identification', message: 'identity-offline' }]);
  });

  test.each(['resposta vazia', 'HTTP recusado', 'rede indisponível'])('identificação falha mantém rótulo neutro e mostra a causa: %s', async (failure) => {
    await useServers.getState().load();
    const m = await import('@hangar/core/src/paraglide/messages');
    if (failure === 'HTTP recusado') probe.mockResolvedValueOnce(new Response(JSON.stringify({ detail: 'identity-refused' }), { status: 503 }));
    if (failure === 'rede indisponível') probe.mockRejectedValueOnce(new Error('identity-offline'));

    useServers.getState().add({ baseUrl: 'http://10.0.2.2:8765', token: 'abc' });
    await settle();

    expect(useServers.getState().active()?.label).toBe(m.native_settings_group_server());
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers[0].label).toBe(m.native_settings_group_server());
    const cause = failure === 'resposta vazia' ? m.mobile_machines_invalid_response()
      : failure === 'HTTP recusado' ? '503: identity-refused' : 'identity-offline';
    expect(takeWarnings()).toEqual([{ tipo: 'identification', message: cause }]);
  });

  test('cadastro salvo descoberto durante load conserva apelido e não consulta nome', async () => {
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    const loading = useServers.getState().load();
    const saved = { ...SAVED_SERVER, baseUrl: 'http://10.0.2.2:8765', label: '10' };
    useServers.getState().add({ baseUrl: saved.baseUrl, token: 'renewed' });

    read.resolve(JSON.stringify({ servers: [saved], activeId: saved.id }));
    await loading;
    await settle();
    useServers.getState().add({ baseUrl: saved.baseUrl, token: 'latest' });
    await settle();

    const expected = { ...saved, token: 'latest' };
    expect(useServers.getState().servers).toEqual([expected]);
    expect(JSON.parse(vault.get(VAULT_KEY)!).servers).toEqual([expected]);
    expect(probe).not.toHaveBeenCalled();
  });
});

test('add/setActive/remove persistem', async () => {
  await useServers.getState().load();
  const s = useServers.getState().add({ baseUrl: 'http://10.0.0.2:8765/', token: 'abc' });
  expect(s.baseUrl).toBe('http://10.0.0.2:8765'); // sem barra final
  expect(useServers.getState().active()?.id).toBe(s.id);
  useServers.getState().remove(s.id);
  expect(useServers.getState().active()).toBeNull();
});

const PAIR = { local_session: 'api', alias: 'casa', owner: 'Ana', session: 'web', address: 'https://casa.ts.net:8443', token: 'tp' };

describe('entradas de par externo', () => {
  test('entrada temporária nunca troca o token do dono no mesmo endereço', async () => {
    await useServers.getState().load();
    useServers.getState().applyPairs([PAIR]);
    const dono = useServers.getState().add({ baseUrl: 'https://casa.ts.net:8443', token: 'dono' });
    const lista = useServers.getState().servers;
    expect(lista).toHaveLength(2);
    expect(lista.find((s) => s.ephemeral)?.token).toBe('tp');
    expect(dono.token).toBe('dono');
    expect(dono.invite).toBeFalsy();
  });

  test('não é gravada, e abrir a sessão dela não troca a ativa guardada', async () => {
    await useServers.getState().load();
    const dono = useServers.getState().add({ baseUrl: 'http://10.0.0.2:8765', token: 'abc' });
    useServers.getState().applyPairs([PAIR]);
    const par = useServers.getState().servers.find((s) => s.ephemeral)!;
    useServers.getState().ensureActive(par.id);
    useServers.getState().rememberLan(dono.id, { url: '', id: '' });
    await Promise.resolve();
    const SecureStore = await import('expo-secure-store');
    const salvo = JSON.parse((await SecureStore.getItemAsync('cp_servers_v1'))!);
    expect(salvo.servers.map((s: { id: string }) => s.id)).toEqual([dono.id]);
    expect(salvo.activeId).toBe(dono.id);
  });

  test('401 em entrada de convite marca encerrado, nunca remove nem acusa o token', async () => {
    await useServers.getState().load();
    useServers.getState().applyPairs([PAIR]);
    const par = useServers.getState().servers.find((s) => s.ephemeral)!;
    useServers.getState().markInvalid(par.id);
    const depois = useServers.getState().servers.find((s) => s.id === par.id);
    expect(depois?.inviteEnded).toBe(true);
    expect(useServers.getState().aviso).toBeNull();
  });

  test('par que acabou leva a entrada embora', async () => {
    await useServers.getState().load();
    useServers.getState().applyPairs([PAIR]);
    useServers.getState().applyPairs([]);
    expect(useServers.getState().servers).toHaveLength(0);
  });

  test('sair da conversa de fora volta a ativa para a máquina própria', async () => {
    await useServers.getState().load();
    const dono = useServers.getState().add({ baseUrl: 'http://10.0.0.2:8765', token: 'abc' });
    useServers.getState().applyPairs([PAIR]);
    useServers.getState().ensureActive(useServers.getState().servers.find((s) => s.ephemeral)!.id);
    useServers.getState().ensureOwnActive();
    expect(useServers.getState().activeId).toBe(dono.id);
  });

  test('remover a ativa nunca escolhe a entrada temporária como nova ativa', async () => {
    await useServers.getState().load();
    useServers.getState().applyPairs([PAIR]);
    const outra = { id: 's_b', label: 'b', baseUrl: 'http://10.0.0.3:8765', token: 'b' };
    const ativa = { id: 's_a', label: 'a', baseUrl: 'http://10.0.0.2:8765', token: 'a' };
    useServers.setState({ servers: [...useServers.getState().servers, outra, ativa], activeId: ativa.id });
    expect(useServers.getState().servers[0].ephemeral).toBe(true);
    useServers.getState().remove(ativa.id);
    expect(useServers.getState().activeId).toBe(outra.id);
    useServers.getState().remove(useServers.getState().servers.find((s) => s.ephemeral)!.id);
    expect(useServers.getState().activeId).toBe(outra.id);
  });

  test('máquinas próprias deixam a entrada temporária de fora', async () => {
    await useServers.getState().load();
    useServers.getState().add({ baseUrl: 'http://10.0.0.2:8765', token: 'abc' });
    useServers.getState().applyPairs([PAIR]);
    expect(ownServers(useServers.getState().servers).map((s) => s.baseUrl)).toEqual(['http://10.0.0.2:8765']);
  });
});

describe('a demonstração sai quando chega outra entrada', () => {
  const DEMO = { id: 'demo', label: 'Demonstração', baseUrl: DEMO_BASE_URL, token: DEMO_TOKEN };
  const MACHINE = { id: 'pc', label: 'pc', baseUrl: 'https://pc.test', token: 'pc-token' };
  const saveDemo = () => vault.set(VAULT_KEY, JSON.stringify({ servers: [DEMO], activeId: DEMO.id }));

  test('sozinha, ela fica e continua ativa', async () => {
    saveDemo();
    await useServers.getState().load();
    expect(useServers.getState()).toMatchObject({ servers: [DEMO], activeId: DEMO.id });
  });

  test.each([
    ['adicionar máquina', () => useServers.getState().add({ baseUrl: MACHINE.baseUrl, token: MACHINE.token, label: 'pc' }), MACHINE.baseUrl],
    ['importar', () => useServers.getState().appendImported([MACHINE]), MACHINE.baseUrl],
    ['entrar pelo Connect', () => useServers.getState().addConnected(MACHINE), MACHINE.baseUrl],
    ['aceitar convite', () => useServers.getState().addInvite({ address: 'https://ana.test', token: 'guest', owner: 'Ana', session: 's1' }), 'https://ana.test'],
    ['convite aceito sem ativar', () => useServers.getState().addInvite({ address: 'https://ana.test', token: 'guest', owner: 'Ana', session: 's1' }, false), 'https://ana.test'],
  ])('%s tira a demonstração e acerta a ativa', async (_name, enter, baseUrl) => {
    saveDemo();
    await useServers.getState().load();
    enter();
    await settle();
    expect(useServers.getState().servers.map((s) => s.baseUrl)).toEqual([baseUrl]);
    expect(useServers.getState().active()?.baseUrl).toBe(baseUrl);
    const saved = JSON.parse(vault.get(VAULT_KEY)!);
    expect(saved.servers.map((s: { baseUrl: string }) => s.baseUrl)).toEqual([baseUrl]);
    expect(saved.activeId).toBe(useServers.getState().activeId);
  });

  test('par de fora também a tira', async () => {
    saveDemo();
    await useServers.getState().load();
    useServers.getState().applyPairs([PAIR]);
    expect(useServers.getState().servers.map((s) => s.baseUrl)).toEqual([PAIR.address]);
    expect(useServers.getState().active()?.baseUrl).toBe(PAIR.address);
  });

  test('máquina adicionada com o cofre ainda sem ler tira a guardada', async () => {
    saveDemo();
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    const loading = useServers.getState().load();
    const added = useServers.getState().add({ baseUrl: MACHINE.baseUrl, token: MACHINE.token, label: 'pc' });
    read.resolve(vault.get(VAULT_KEY)!);
    await loading;
    expect(useServers.getState()).toMatchObject({ servers: [added], activeId: added.id });
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: [added], activeId: added.id });
  });

  test('lista guardada com as duas é limpa ao abrir e fica gravada', async () => {
    vault.set(VAULT_KEY, JSON.stringify({ servers: [DEMO, SAVED_SERVER], activeId: DEMO.id }));
    await useServers.getState().load();
    expect(useServers.getState()).toMatchObject(SAVED);
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(SAVED);
  });
});

describe('importação só acrescenta', () => {
  const imported = { id: 'saved', label: 'fixture-imported', baseUrl: 'https://imported.test', token: 'imported-token' };

  test('preserva credenciais, flags e ativa e deduplica duas importações', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();
    const first = useServers.getState().appendImported([{ ...SAVED_SERVER, token: 'overwrite', label: 'overwrite', disabled: true }, imported]);
    const second = useServers.getState().appendImported([imported]);
    await settle();
    expect(first).toHaveLength(1);
    expect(first[0].id).not.toBe(SAVED_SERVER.id);
    expect(second).toEqual([]);
    expect(useServers.getState().servers).toEqual([SAVED_SERVER, first[0]]);
    expect(useServers.getState().activeId).toBe(SAVED_SERVER.id);
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: [SAVED_SERVER, first[0]], activeId: SAVED_SERVER.id });
  });

  test('reaplica importação durante hidratação contra a lista recuperada sem sobrescrevê-la', async () => {
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);
    const loading = useServers.getState().load();
    useServers.getState().appendImported([{ ...SAVED_SERVER, token: 'overwrite' }, imported]);
    expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
    read.resolve(JSON.stringify(SAVED));
    await loading;
    expect(useServers.getState().servers[0]).toEqual(SAVED_SERVER);
    expect(useServers.getState().servers).toHaveLength(2);
    expect(new Set(useServers.getState().servers.map((s) => s.id)).size).toBe(2);
    expect(useServers.getState().activeId).toBe(SAVED_SERVER.id);
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual({ servers: useServers.getState().servers, activeId: SAVED_SERVER.id });
  });

  test('primeira nova vira ativa quando não há ativa', async () => {
    await useServers.getState().load();
    useServers.getState().appendImported([imported]);
    expect(useServers.getState().active()?.baseUrl).toBe(imported.baseUrl);
  });
});

describe('update de máquina própria', () => {
  const serverWithIdentity = { ...SAVED_SERVER, lan: { url: '', id: SAVED_SERVER.lan.id } };

  test('trocar URL descarta a LAN antiga, preserva a identidade e não duplica na importação', async () => {
    const { baseOf, decidirRota } = await import('@hangar/core');
    const oldServer = { ...SAVED_SERVER, baseUrl: 'http://127.0.0.1:8765' };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [oldServer], activeId: oldServer.id }));
    await useServers.getState().load();
    await decidirRota(useServers.getState().active()!);
    expect(baseOf(oldServer)).toBe(oldServer.baseUrl);

    useServers.getState().update(oldServer.id, { baseUrl: 'http://10.0.0.4:8765' });

    expect(baseOf(useServers.getState().active()!)).not.toBe(oldServer.baseUrl);
    expect(useServers.getState().active()!.lan).toEqual({ url: '', id: oldServer.lan!.id });
    await useServers.getState().load();
    expect(useServers.getState().active()).toEqual({ ...serverWithIdentity, baseUrl: 'http://10.0.0.4:8765' });
    expect(useServers.getState().appendImported([{ ...oldServer, id: 'imported-alias', baseUrl: 'https://owner.tail.ts.net' }])).toEqual([]);
    expect(useServers.getState().servers).toHaveLength(1);
    expect(useServers.getState().activeId).toBe(oldServer.id);
  });

  test.each([
    { label: 'Outro nome' },
    { baseUrl: 'http://127.0.0.1:8765' },
  ])('mantém rota e LAN sem mudança de URL: %j', async (patch) => {
    const { baseOf, decidirRota, rotaDecidida } = await import('@hangar/core');
    const oldServer = { ...SAVED_SERVER, baseUrl: 'http://127.0.0.1:8765' };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [oldServer], activeId: oldServer.id }));
    await useServers.getState().load();
    await decidirRota(useServers.getState().active()!);

    useServers.getState().update(oldServer.id, patch);
    await useServers.getState().load();

    expect(rotaDecidida(oldServer.id)).toBe(true);
    expect(baseOf(useServers.getState().active()!)).toBe(oldServer.baseUrl);
    expect(useServers.getState().active()).toEqual({ ...oldServer, ...patch });
  });

  test('persiste a edição sem trocar id, token ou ativa e sobrevive ao load', async () => {
    const other = { ...SAVED_SERVER, id: 'other', token: 'other-token', baseUrl: 'http://10.0.0.3:8765' };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [SAVED_SERVER, other], activeId: other.id }));
    await useServers.getState().load();
    const patch = { label: 'Máquina editada', baseUrl: 'http://10.0.0.4:8765', id: 'changed', token: 'changed', activeId: 'changed' };

    useServers.getState().update(SAVED_SERVER.id, patch);
    await settle();

    const expected = { servers: [{ ...serverWithIdentity, label: patch.label, baseUrl: patch.baseUrl }, other], activeId: other.id };
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(expected);
    await useServers.getState().load();
    expect(useServers.getState()).toMatchObject(expected);
  });

  test.each([
    [{ label: 'Outro nome' }, { ...SAVED_SERVER, label: 'Outro nome' }],
    [{ baseUrl: 'http://10.0.0.4:8765' }, { ...serverWithIdentity, baseUrl: 'http://10.0.0.4:8765' }],
  ])('aceita edição parcial: %j', async (patch, expected) => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();

    useServers.getState().update(SAVED_SERVER.id, patch);
    await useServers.getState().load();

    expect(useServers.getState().servers).toEqual([expected]);
    expect(useServers.getState().activeId).toBe(SAVED_SERVER.id);
  });

  test('id inexistente não cria entrada nem troca a ativa', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();

    useServers.getState().update('missing', { label: 'Não criar', baseUrl: 'http://10.0.0.4:8765' });
    await useServers.getState().load();

    expect(useServers.getState()).toMatchObject(SAVED);
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(SAVED);
  });

  test('não edita convite salvo nem temporário', async () => {
    const invite = { ...SAVED_SERVER, id: 'invite', label: 'Convite', token: 'guest-token', invite: true };
    const saved = { servers: [SAVED_SERVER, invite], activeId: SAVED_SERVER.id };
    vault.set(VAULT_KEY, JSON.stringify(saved));
    await useServers.getState().load();
    useServers.getState().applyPairs([PAIR]);
    const before = structuredClone(useServers.getState().servers);

    for (const server of before.filter((s) => s.invite)) {
      useServers.getState().update(server.id, { label: 'Não editar', baseUrl: 'http://10.0.0.4:8765' });
    }
    await useServers.getState().load();

    expect(useServers.getState().servers).toEqual(before);
    expect(useServers.getState().activeId).toBe(SAVED_SERVER.id);
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(saved);
  });

  test('aguarda o cofre ilegível e reaplica a edição sem perder máquinas recuperadas', async () => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado'));
    await useServers.getState().load();
    useServers.getState().limparAviso();
    const read = Promise.withResolvers<string>();
    vi.mocked(SecureStore.getItemAsync).mockReturnValueOnce(read.promise);

    useServers.getState().update(SAVED_SERVER.id, { label: 'Máquina recuperada' });
    await settle();

    expect(useServers.getState().vaultReadable).toBe(false);
    expect(SecureStore.setItemAsync).not.toHaveBeenCalled();
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(SAVED));
    const unseen = { ...SAVED_SERVER, id: 'unseen', baseUrl: 'http://10.0.0.5:8765', token: 'unseen-token' };
    read.resolve(JSON.stringify({ servers: [SAVED_SERVER, unseen], activeId: unseen.id }));
    await useServers.getState().load();

    const expected = { servers: [{ ...SAVED_SERVER, label: 'Máquina recuperada' }, unseen], activeId: unseen.id };
    expect(useServers.getState()).toMatchObject({ ...expected, vaultReadable: true, aviso: null });
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(expected);
    await useServers.getState().load();
    expect(useServers.getState()).toMatchObject(expected);
  });

  test.each([
    ['http://10.0.0.3:8765', 'http://10.0.0.3:8765'],
    ['http://10.0.0.3:8765///', 'http://10.0.0.3:8765'],
    ['http://10.0.0.3:8765', 'http://10.0.0.3:8765///'],
  ])('recusa URL de outra máquina sem alterar memória ou cofre: %s / %s', async (baseUrl, savedUrl) => {
    const other = { ...SAVED_SERVER, id: 'other', baseUrl: savedUrl, token: 'other-token' };
    const saved = { servers: [SAVED_SERVER, other], activeId: other.id };
    vault.set(VAULT_KEY, JSON.stringify(saved));
    await useServers.getState().load();

    expect(() => useServers.getState().update(SAVED_SERVER.id, { label: 'Não editar', baseUrl }))
      .toThrowError('machine_address_duplicate');

    expect(useServers.getState()).toMatchObject(saved);
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(saved));
    await useServers.getState().load();
    expect(useServers.getState()).toMatchObject(saved);
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(saved));
  });

  test.each(['', '/', '///'])('permite a própria URL normalizada sem trocar identidade ou LAN: %s', async (suffix) => {
    vault.set(VAULT_KEY, JSON.stringify(SAVED));
    await useServers.getState().load();

    useServers.getState().update(SAVED_SERVER.id, { label: 'Novo nome', baseUrl: `${SAVED_SERVER.baseUrl}${suffix}` });
    await useServers.getState().load();

    const expected = { servers: [{ ...SAVED_SERVER, label: 'Novo nome' }], activeId: SAVED_SERVER.id };
    expect(useServers.getState()).toMatchObject(expected);
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(expected);
  });

  test('URL de convite não conflita nem funde as entradas', async () => {
    const invite = { ...SAVED_SERVER, id: 'invite', baseUrl: 'http://10.0.0.3:8765', token: 'guest-token', invite: true };
    vault.set(VAULT_KEY, JSON.stringify({ servers: [SAVED_SERVER, invite], activeId: SAVED_SERVER.id }));
    await useServers.getState().load();

    useServers.getState().update(SAVED_SERVER.id, { baseUrl: invite.baseUrl });
    await useServers.getState().load();

    const expected = { servers: [{ ...serverWithIdentity, baseUrl: invite.baseUrl }, invite], activeId: SAVED_SERVER.id };
    expect(useServers.getState()).toMatchObject(expected);
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(expected);
  });

  test('recusa conhecida com cofre ilegível não fica pendente nem impede uma edição válida de recuperar', async () => {
    const other = { ...SAVED_SERVER, id: 'other', baseUrl: 'http://10.0.0.3:8765', token: 'other-token' };
    const saved = { servers: [SAVED_SERVER, other], activeId: other.id };
    vault.set(VAULT_KEY, JSON.stringify(saved));
    await useServers.getState().load();
    vi.mocked(SecureStore.getItemAsync).mockRejectedValueOnce(new Error('bloqueado'));
    await useServers.getState().load();

    expect(() => useServers.getState().update(SAVED_SERVER.id, { baseUrl: `${other.baseUrl}/` }))
      .toThrowError('machine_address_duplicate');
    expect(useServers.getState()).toMatchObject({ ...saved, vaultReadable: false });
    expect(vault.get(VAULT_KEY)).toBe(JSON.stringify(saved));

    useServers.getState().update(SAVED_SERVER.id, { label: 'Edição válida' });
    await useServers.getState().load();

    const expected = { servers: [{ ...SAVED_SERVER, label: 'Edição válida' }, other], activeId: other.id };
    expect(useServers.getState()).toMatchObject({ ...expected, vaultReadable: true, aviso: null });
    expect(JSON.parse(vault.get(VAULT_KEY)!)).toEqual(expected);
    await useServers.getState().load();
    expect(useServers.getState()).toMatchObject(expected);
  });
});
