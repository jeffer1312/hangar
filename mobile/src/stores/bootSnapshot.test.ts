import { describe, expect, test } from 'vitest';
import type { Server, SessionInfo, Slot } from '@hangar/core';
import {
  BOOT_SNAPSHOT_KEY,
  BOOT_SNAPSHOT_TTL_MS,
  MAX_SNAPSHOT_REPLY_CHARS,
  MAX_SNAPSHOT_SESSIONS_PER_SERVER,
  clearBootSnapshot,
  loadBootSnapshot,
  saveBootSnapshot,
  type SnapshotStorage,
} from './bootSnapshot';

function memoryStorage(): SnapshotStorage & { map: Map<string, string> } {
  const map = new Map<string, string>();
  return {
    map,
    getString: (key) => map.get(key),
    set: (key, value) => { map.set(key, value); },
    remove: (key) => { map.delete(key); },
  };
}

const NOW = 1_700_000_000_000;

const ownServer = (id: string): Server => ({
  id,
  label: `Máquina ${id}`,
  baseUrl: `https://${id}.example`,
  token: 'segredo-nao-pode-vazar',
  ownerToken: 'outro-segredo',
});

describe('bootSnapshot', () => {
  test('grava e lê snapshot enxuto sem tokens nem campos transitórios pesados', () => {
    const storage = memoryStorage();
    const servers: Server[] = [
      ownServer('s1'),
      { ...ownServer('inv'), invite: true },
      { ...ownServer('eph'), ephemeral: true },
    ];
    const longReply = 'x'.repeat(MAX_SNAPSHOT_REPLY_CHARS + 80);
    const s1Sessions: SessionInfo[] = [
      {
        name: 'main',
        state: 'working',
        provider: 'claude',
        headless: true,
        cwd: '/repo',
        last_activity: 100,
        last_reply: longReply,
        question: 'permitir execução?',
        options: ['sim', 'não'],
        status_line: 'linha longa transitoria',
      },
    ];
    const slots = new Map<string, Slot>([
      ['s1', { sessions: s1Sessions, error: null }],
      ['inv', { sessions: [{ name: 'convidado', state: 'idle' }], error: null }],
      ['eph', { sessions: [{ name: 'efemero', state: 'idle' }], error: null }],
    ]);

    saveBootSnapshot(storage, servers, slots, NOW);
    const raw = storage.getString(BOOT_SNAPSHOT_KEY);
    expect(raw).toBeDefined();
    expect(raw).not.toContain('segredo-nao-pode-vazar');
    expect(raw).not.toContain('outro-segredo');
    expect(raw).not.toContain('permitir execução?');
    expect(raw).not.toContain('linha longa transitoria');

    const loaded = loadBootSnapshot(storage, NOW + 5_000);
    expect(loaded).not.toBeNull();
    expect(loaded!.servers).toEqual([{ id: 's1', label: 'Máquina s1', baseUrl: 'https://s1.example' }]);
    expect(Object.keys(loaded!.byServer)).toEqual(['s1']);
    expect(loaded!.byServer.s1).toHaveLength(1);
    expect(loaded!.byServer.s1[0].name).toBe('main');
    expect(loaded!.byServer.s1[0].last_reply?.length).toBeLessThanOrEqual(MAX_SNAPSHOT_REPLY_CHARS);
    expect(loaded!.byServer.s1[0].question).toBeUndefined();
    expect(loaded!.byServer.s1[0].options).toBeUndefined();
    expect(loaded!.byServer.s1[0].status_line).toBeUndefined();
  });

  test('o subagente continua subagente na abertura do app, para não piscar na lista', () => {
    const storage = memoryStorage();
    const sessions: SessionInfo[] = [{ name: 'sub', state: 'working', linked_by: 'pai', subagent: true, opened_as: 'rever' }];
    saveBootSnapshot(storage, [ownServer('s1')], new Map<string, Slot>([['s1', { sessions, error: null }]]), NOW);
    expect(loadBootSnapshot(storage, NOW)!.byServer.s1[0]).toMatchObject({ linked_by: 'pai', subagent: true, opened_as: 'rever' });
  });

  test('limita quantidade por servidor mantendo as mais recentes por last_activity', () => {
    const storage = memoryStorage();
    const sessions: SessionInfo[] = Array.from({ length: MAX_SNAPSHOT_SESSIONS_PER_SERVER + 15 }, (_, i) => ({
      name: `sess-${i}`,
      state: 'idle',
      last_activity: i,
    }));
    const slots = new Map<string, Slot>([['s1', { sessions, error: null }]]);

    saveBootSnapshot(storage, [ownServer('s1')], slots, NOW);
    const loaded = loadBootSnapshot(storage, NOW);
    expect(loaded!.byServer.s1).toHaveLength(MAX_SNAPSHOT_SESSIONS_PER_SERVER);
    expect(loaded!.byServer.s1[0].name).toBe(`sess-${MAX_SNAPSHOT_SESSIONS_PER_SERVER + 14}`);
    expect(loaded!.byServer.s1.at(-1)!.name).toBe('sess-15');
  });

  test('a sessão da bancada não entra: voltaria à lista sem a marca ao abrir o app', () => {
    const storage = memoryStorage();
    const sessions: SessionInfo[] = [{ name: 'minha', state: 'idle' }, { name: 'tarefa', state: 'working', bench_env: 'clean' }];
    saveBootSnapshot(storage, [ownServer('s1')], new Map<string, Slot>([['s1', { sessions, error: null }]]), NOW);
    expect(loadBootSnapshot(storage, NOW)!.byServer.s1.map((s) => s.name)).toEqual(['minha']);
  });

  test('descarta snapshot expirado ou com relógio no futuro e remove a chave', () => {
    const storage = memoryStorage();
    const slots = new Map<string, Slot>([['s1', { sessions: [{ name: 'a', state: 'idle' }], error: null }]]);
    saveBootSnapshot(storage, [ownServer('s1')], slots, NOW);

    expect(loadBootSnapshot(storage, NOW + BOOT_SNAPSHOT_TTL_MS + 1)).toBeNull();
    expect(storage.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();

    saveBootSnapshot(storage, [ownServer('s1')], slots, NOW + 120_000);
    expect(loadBootSnapshot(storage, NOW)).toBeNull();
    expect(storage.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();
  });

  test('descarta JSON corrompido ou esquema inválido sem lançar', () => {
    const storage = memoryStorage();
    storage.set(BOOT_SNAPSHOT_KEY, '{invalido');
    expect(loadBootSnapshot(storage, NOW)).toBeNull();
    expect(storage.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();

    storage.set(BOOT_SNAPSHOT_KEY, JSON.stringify({ v: 99, savedAt: NOW, servers: [], byServer: {} }));
    expect(loadBootSnapshot(storage, NOW)).toBeNull();
    expect(storage.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();

    // O formato anterior não dizia quais sessões eram da bancada.
    storage.set(BOOT_SNAPSHOT_KEY, JSON.stringify({ v: 1, savedAt: NOW, servers: [{ id: 'a', label: 'A', baseUrl: 'http://a' }],
      byServer: { a: [{ name: 'bench-1', state: 'working' }] } }));
    expect(loadBootSnapshot(storage, NOW)).toBeNull();
    expect(storage.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();
  });

  test('remove snapshot quando não há sessões próprias para guardar', () => {
    const storage = memoryStorage();
    const slots = new Map<string, Slot>([['s1', { sessions: [{ name: 'a', state: 'idle' }], error: null }]]);
    saveBootSnapshot(storage, [ownServer('s1')], slots, NOW);
    expect(storage.getString(BOOT_SNAPSHOT_KEY)).toBeDefined();

    saveBootSnapshot(storage, [], new Map(), NOW);
    expect(storage.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();

    saveBootSnapshot(storage, [ownServer('s1')], slots, NOW);
    clearBootSnapshot(storage);
    expect(storage.getString(BOOT_SNAPSHOT_KEY)).toBeUndefined();
  });

  test('preserva problema em sessões caídas e descarta mortas genéricas', () => {
    const storage = memoryStorage();
    const sessions: SessionInfo[] = [
      { name: 'caida', state: 'dead', problema: 'terminal_out_of_memory', lifecycle_id: 'life-1', last_activity: 20 },
      { name: 'morta-comum', state: 'dead', last_activity: 30 },
    ];
    saveBootSnapshot(storage, [ownServer('s1')], new Map([['s1', { sessions, error: null }]]), NOW);

    const loaded = loadBootSnapshot(storage, NOW);
    expect(loaded!.byServer.s1).toHaveLength(1);
    expect(loaded!.byServer.s1[0]).toMatchObject({
      name: 'caida',
      state: 'dead',
      problema: 'terminal_out_of_memory',
      lifecycle_id: 'life-1',
    });
  });
});
