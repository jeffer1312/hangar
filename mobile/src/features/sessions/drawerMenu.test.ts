import { expect, it } from 'vitest';
import type { AggSession, CotaContaResumo } from '@hangar/core';
import { accountSummary, initials, recentSessions, serversOnline } from './drawerMenu';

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

it('cota: conta ativa com as janelas lidas', () => {
  const configs = [{ path: '/a', label: 'Outra', active: false }, { path: '/b', label: 'Felizardo e Batista', active: true }];
  const cotas = [{ id: 'claude:/b', estado: 'lida', janelas: [{ rotulo: '5h', pct: 27.4 }, { rotulo: '7d', pct: 10 }] }] as CotaContaResumo[];
  expect(accountSummary(configs, cotas)).toEqual({ label: 'Felizardo e Batista', quota: '5h 27% · 7d 10%' });
});

it('cota: sem leitura mostra só a conta; sem conta ativa, nada', () => {
  const configs = [{ path: '/b', label: 'Felizardo e Batista', active: true }];
  expect(accountSummary(configs, [])).toEqual({ label: 'Felizardo e Batista', quota: '' });
  expect(accountSummary([{ path: '/b', label: 'X', active: false }], [])).toBeNull();
});

it('iniciais: duas palavras dão as duas primeiras letras; uma palavra, as duas primeiras dela', () => {
  expect(initials('Jefferson Felizardo')).toBe('JF');
  expect(initials('felizardo - pmedico')).toBe('FP');
  expect(initials('acme')).toBe('AC');
  expect(initials('ana@exemplo.com')).toBe('AE');
});

it('servidores ligados: só conta com mais de uma máquina, e ligada é a que respondeu sem erro', () => {
  expect(serversOnline([{ loaded: true, error: null }])).toBeNull();
  expect(serversOnline([{ loaded: true, error: null }, { loaded: true, error: 'offline' }, { loaded: false, error: null }]))
    .toEqual({ online: 1, total: 3 });
});
