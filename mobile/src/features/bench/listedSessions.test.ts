import { expect, it } from 'vitest';
import type { AggSession, ServerBucket } from '@hangar/core';
import { isBenchSession, listedRows } from './listedSessions';

const row = (name: string, bench_env?: string | null) => ({ name, state: 'idle', serverId: 'casa', bench_env }) as AggSession;

it('a sessão da bancada sai da lista e as outras ficam', () => {
  expect(listedRows([row('minha'), row('tarefa', 'clean'), row('nula', null)]).map((r) => r.name)).toEqual(['minha', 'nula']);
});

it('sem a linha, a sessão só vale como comum depois que a lista do servidor chegou', () => {
  const list = (loaded: boolean, error: string | null = null) => [{ server: { id: 'casa' }, loaded, error }] as ServerBucket[];
  const rows = [row('minha'), row('tarefa', 'clean')];
  expect(isBenchSession({ rows, byServer: list(false) }, 'casa', 'minha')).toBe(false);
  expect(isBenchSession({ rows, byServer: list(true) }, 'casa', 'tarefa')).toBe(true);
  expect(isBenchSession({ rows, byServer: list(false) }, 'casa', 'nova')).toBe(true);
  expect(isBenchSession({ rows, byServer: list(true) }, 'casa', 'nova')).toBe(false);
});

it('na queda do servidor vale a última linha vista de cada sessão', () => {
  const down = { rows: [], byServer: [{ server: { id: 'casa' }, loaded: true, error: 'offline' }] as unknown as ServerBucket[] };
  for (const name of ['comum', 'medida']) isBenchSession({ rows: [row('comum'), row('medida', 'clean')] }, 'casa', name);
  expect(isBenchSession(down, 'casa', 'comum')).toBe(false);
  expect(isBenchSession(down, 'casa', 'medida')).toBe(true);
  expect(isBenchSession(down, 'casa', 'nunca-vista')).toBe(true);
});

it('a mesma lista devolve sempre o mesmo valor: o seletor do store não redesenha à toa', () => {
  const plain = [row('minha')];
  const mixed = [row('minha'), row('tarefa', 'user')];
  expect(listedRows(plain)).toBe(plain);
  expect(listedRows(mixed)).toBe(listedRows(mixed));
  expect(listedRows(undefined)).toBeUndefined();
});

it('o subagente sai da lista e dos pares de quem o abriu; sem pai ele volta', () => {
  const pair = (name: string, extra: Partial<AggSession>) => ({ ...row(name), pair_gid: 'g', ...extra }) as AggSession;
  const sub = { subagent: true, linked_by: 'pai' };
  const alone = listedRows([pair('pai', { pair_peers: ['sub'] }), pair('sub', { ...sub, pair_peers: ['pai'] })]);
  expect(alone.map((r) => [r.name, r.pair_gid, r.pair_peers])).toEqual([['pai', null, null]]);
  const grouped = listedRows([pair('pai', { pair_peers: ['sub', 'irma'] }), pair('irma', { pair_peers: ['pai'] }), pair('sub', sub)]);
  expect(grouped.map((r) => [r.name, r.pair_gid, r.pair_peers])).toEqual([['pai', 'g', ['irma']], ['irma', 'g', ['pai']]]);
  expect(listedRows([pair('sub', { subagent: true, linked_by: null })])).toHaveLength(1);
});

it('a linha de quem abriu um subagente não muda de objeto a cada publicação da lista', () => {
  const parent = { ...row('pai'), pair_gid: 'g', pair_peers: ['sub'] } as AggSession;
  const sub = { ...row('sub'), subagent: true, linked_by: 'pai' } as AggSession;
  expect(listedRows([parent, sub])[0]).toBe(listedRows([parent, { ...sub, state: 'working' }])[0]);
});
