import { expect, it } from 'vitest';
import type { AggSession } from '@hangar/core';
import { initials, recentSessions, serversOnline } from './drawerMenu';

const row = (name: string, state: AggSession['state'], last_activity: number | null) =>
  ({ name, state, last_activity, serverId: 'casa' }) as AggSession;

it('recentes: as mais novas primeiro, sem as encerradas e no limite pedido', () => {
  const rows = [row('velha', 'idle', 10), row('morta', 'dead', 99), row('nova', 'working', 50), row('sem-data', 'idle', null), row('meio', 'awaiting_input', 30)];
  expect(recentSessions(rows, 3).map((r) => r.name)).toEqual(['nova', 'meio', 'velha']);
});

it('recentes: sem as ocultas nem a de fora presa a uma oculta', () => {
  const rows = [row('visivel', 'idle', 10), { ...row('oculta', 'idle', 30), hidden_from_list: true },
    { ...row('convidada', 'idle', 20), serverId: 'fora', outside: { localServerId: 'casa', localSession: 'oculta' } } as AggSession];
  expect(recentSessions(rows, 5).map((r) => r.name)).toEqual(['visivel']);
});

it('recentes: sem as da bancada', () => {
  const rows = [row('minha', 'idle', 10), { ...row('tarefa', 'working', 30), bench_env: 'clean' }];
  expect(recentSessions(rows, 5).map((r) => r.name)).toEqual(['minha']);
});

it('iniciais: duas palavras dão as duas primeiras letras; uma palavra, as duas primeiras dela', () => {
  expect(initials('Jefferson Felizardo')).toBe('JF');
  expect(initials('felizardo - pmedico')).toBe('FP');
  expect(initials('acme')).toBe('AC');
  expect(initials('ana@exemplo.com')).toBe('AE');
});

it('servidores ligados: só as máquinas do dono já lidas, com mais de uma, e ligada é a que respondeu sem erro', () => {
  const own = {};
  expect(serversOnline([{ server: own, loaded: true, error: null }])).toBeNull();
  expect(serversOnline([{ server: own, loaded: true, error: null }, { server: own, loaded: true, error: 'offline' },
    { server: own, loaded: false, error: null }, { server: { invite: { id: 'x' } } as never, loaded: true, error: null },
    { server: { disabled: true }, loaded: false, error: null }]))
    .toEqual({ online: 1, total: 2 });
});
