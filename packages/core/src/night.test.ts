import { describe, expect, test } from 'vitest';
import { canAuthorize, defaultNightEnd, joinNights, newNightId, nightConversation, nightCountdown, nightEnd, nightGroups, nightKindLabel, type NightKind, type NightReport, type NightWaiting } from './night';

const at = (h: number, min: number) => new Date(2026, 0, 15, h, min);
const hours = (from: Date, to: Date) => (to.getTime() - from.getTime()) / 3_600_000;
const report = (patch: Partial<NightReport>): NightReport => ({ id: 'n-1', started_at: 10, ended_at: 20, seen: false, waiting: [], choices: [],
  finished: [], working: [], ...patch });
const waiting = (patch: Partial<NightWaiting>): NightWaiting => ({ id: 'w1', key: 'k', session: 's', kind: 'merge', detail: '', pr: null, at: 1, resolved: false, ...patch });

describe('hora do fim', () => {
  test('a hora escolhida é a próxima vez que ela chega', () => {
    const end = nightEnd(at(23, 40), 6 * 60);
    expect([end.getDate(), end.getHours(), end.getMinutes()]).toEqual([16, 6, 0]);
    expect(nightEnd(at(1, 0), 6 * 60).getDate()).toBe(15);
  });

  test('não passa de 12 horas nem termina antes de começar', () => {
    for (const minute of [23 * 60 + 40, 23 * 60 + 30, 12 * 60 + 30, 18 * 60]) {
      const span = hours(at(23, 40), nightEnd(at(23, 40), minute));
      expect(span).toBeGreaterThan(0);
      expect(span).toBeLessThanOrEqual(12);
    }
  });

  test('começa nas 6 da manhã à noite e em 7 horas durante o dia', () => {
    expect(defaultNightEnd(at(23, 40)).getHours()).toBe(6);
    expect(Math.round(hours(at(10, 0), defaultNightEnd(at(10, 0))))).toBe(7);
  });
});

test('o relatório junta as máquinas da mesma noite e guarda de onde veio cada item', () => {
  const nights = joinNights([
    { serverId: 'a', reports: [report({ seen: true, waiting: [waiting({ at: 9 })] }), report({ id: 'n-0', started_at: 1 })] },
    { serverId: 'b', reports: [report({ started_at: 8, waiting: [waiting({ at: 3 })], working: ['x'] })] },
  ]);
  expect(nights.map((n) => n.id)).toEqual(['n-1', 'n-0']);
  expect(nights[0]).toMatchObject({ started_at: 8, seen: false, serverIds: ['a', 'b'], working: [{ session: 'x', serverId: 'b' }] });
  expect(nights[0].waiting.map((w) => w.serverId)).toEqual(['b', 'a']);
});

test('cada sessão aparece uma vez, com todos os pedidos dela, e a fechada vai para o fim', () => {
  const on = (serverId: string, id: string, closed?: boolean) => ({ ...waiting({ id, session: 'voz', closed }), serverId });
  expect(nightGroups([on('a', '1', true), on('a', '2'), on('b', '3', false), on('a', '4')]).map((g) => [g.serverId, g.closed, g.items.map((i) => i.id)]))
    .toEqual([['a', false, ['2', '4']], ['b', false, ['3']], ['a', true, ['1']]]);
});

test('duas sessões fechadas com o mesmo nome não se misturam', () => {
  const on = (key: string, closed: boolean, id: string) => ({ ...waiting({ id, key, session: 'voz', closed }), serverId: 'a' });
  expect(nightGroups([on('k1', true, '1'), on('k2', true, '2'), on('k1', true, '3'), on('k3', false, '4'), on('k4', false, '5')]).map((g) => g.items.map((i) => i.id)))
    .toEqual([['4', '5'], ['1', '3'], ['2']]);
});

test('o nome usado de novo abre a conversa que fez o pedido', () => {
  const entry = (id: string, mtime: number, live = false) => ({ id, name: 'voz', mtime, live });
  const [before, asked, after, resumed] = [entry('antes', 99), entry('pediu', 500), entry('depois', 900), entry('viva', 950, true)];
  const found = (...list: (typeof before)[]) => nightConversation(list, 'voz', 100)?.id;
  expect([found(after, resumed, asked, before), found(before, resumed), found(before), found()]).toEqual(['pediu', 'viva', 'antes', undefined]);
});

test('o pedido diz o alvo quando ele é um só', () => {
  expect(nightKindLabel(waiting({ kind: 'delete', target: 'AGENTS.md' }))).toContain('AGENTS.md');
  expect(nightKindLabel(waiting({ kind: 'merge', target: 'main' }))).toContain('main');
  expect(nightKindLabel(waiting({ kind: 'delete' }))).not.toContain('undefined');
});

test('só o que o servidor barrou se autoriza pelo relatório', () => {
  expect(canAuthorize(waiting({ kind: 'eas' }))).toBe(true);
  expect(canAuthorize(waiting({ kind: 'permission' }))).toBe(false);
  expect(canAuthorize(waiting({ kind: 'tipo_novo' as NightKind }))).toBe(false);
  expect(canAuthorize(waiting({ resolved: true }))).toBe(false);
});

test('a contagem e o id saem no formato que as pontas esperam', () => {
  expect([nightCountdown(108), nightCountdown(5), nightCountdown(-3)]).toEqual(['1:48', '0:05', '0:00']);
  expect(newNightId(1_800_000_000_000, 0.5)).toMatch(/^[A-Za-z0-9-]{8,64}$/);
});
