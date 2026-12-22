import { expect, it } from 'vitest';
import type { AggSession } from '@hangar/core';
import { listedRows } from './listedSessions';

const row = (name: string, bench_env?: string | null) => ({ name, state: 'idle', serverId: 'casa', bench_env }) as AggSession;

it('a sessão da bancada sai da lista e as outras ficam', () => {
  expect(listedRows([row('minha'), row('tarefa', 'clean'), row('nula', null)]).map((r) => r.name)).toEqual(['minha', 'nula']);
});

it('a mesma lista devolve sempre o mesmo valor: o seletor do store não redesenha à toa', () => {
  const plain = [row('minha')];
  const mixed = [row('minha'), row('tarefa', 'user')];
  expect(listedRows(plain)).toBe(plain);
  expect(listedRows(mixed)).toBe(listedRows(mixed));
  expect(listedRows(undefined)).toBeUndefined();
});
