import { describe, expect, test } from 'vitest';
import { canAuthorize, defaultNightEnd, joinNights, newNightId, nightCountdown, nightDialMinute, nightEnd, type NightReport, type NightWaiting } from './night';

const at = (h: number, min: number) => new Date(2026, 0, 15, h, min);
const hours = (from: Date, to: Date) => (to.getTime() - from.getTime()) / 3_600_000;
const report = (patch: Partial<NightReport>): NightReport => ({ id: 'n-1', started_at: 10, ended_at: 20, seen: false, sessions: 1, waiting: [], choices: [],
  finished: [], working: [], ...patch });
const waiting = (patch: Partial<NightWaiting>): NightWaiting => ({ id: 'w1', key: 'k', session: 's', kind: 'merge', detail: '', pr: null, at: 1, resolved: false, ...patch });

describe('mostrador', () => {
  test('meia-noite em cima, 6 h à direita, de 5 em 5 minutos', () => {
    expect([nightDialMinute(0, -1), nightDialMinute(1, 0), nightDialMinute(0, 1), nightDialMinute(-1, 0)]).toEqual([0, 360, 720, 1080]);
    expect(nightDialMinute(0.013, -1) % 5).toBe(0);
  });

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
  expect(nights[0]).toMatchObject({ started_at: 8, seen: false, sessions: 2, serverIds: ['a', 'b'], working: [{ session: 'x', serverId: 'b' }] });
  expect(nights[0].waiting.map((w) => w.serverId)).toEqual(['b', 'a']);
});

test('só o que o servidor barrou se autoriza pelo relatório', () => {
  expect(canAuthorize(waiting({ kind: 'eas' }))).toBe(true);
  expect(canAuthorize(waiting({ kind: 'permission' }))).toBe(false);
  expect(canAuthorize(waiting({ resolved: true }))).toBe(false);
});

test('a contagem e o id saem no formato que as pontas esperam', () => {
  expect([nightCountdown(108), nightCountdown(5), nightCountdown(-3)]).toEqual(['1:48', '0:05', '0:00']);
  expect(newNightId(1_800_000_000_000, 0.5)).toMatch(/^[A-Za-z0-9-]{8,64}$/);
});
