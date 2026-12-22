import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { configureLocale, localeAtual } from './i18n';
import type { CostsWeekAccount, CostsWeekSpent } from './types';
import { getLocale, overwriteGetLocale } from './paraglide/runtime';
import { averageWeek, currentWeek, pastWeeks, weekAt, weekPickCount, weekVerdict, yieldPerPct, type WeekPoint } from './weekCompare';

const previous = [localeAtual(), getLocale()] as const;
beforeEach(() => { configureLocale({ getLocale: () => 'pt' }); overwriteGetLocale(() => 'pt'); });
afterEach(() => { configureLocale({ getLocale: () => previous[0] }); overwriteGetLocale(() => previous[1]); });

const spent = (fresh: number, cost = 0): CostsWeekSpent => ({ input: fresh, output: 0, cache_write: 0, cache_read: 9e9, cost_input: cost, cost_output: 0, cost_cache_write: 0, cost_cache_read: 0, sessions: 3, subagents: 1 });
const week = (pct: number | null, fresh: number): WeekPoint => ({ pct, fresh, cost: 0, sessions: 0, subagents: 0, start: 0, end: 0 });

describe('esta semana × anteriores', () => {
  it('lê as semanas do servidor, conta só os tokens novos e cai no uso da semana sem o bloco de comparação', () => {
    const account: CostsWeekAccount = { id: 'a', label: '', provedor: 'claude', pct: 40, inicio_ts: 100, reset_ts: 700, lido_ts: 200, uso: spent(5),
      comparar: { atual: spent(80, 2), semanas: [{ inicio_ts: 0, ate_ts: 50, uso: spent(60), pct: 30 }, { inicio_ts: -700, ate_ts: -650, uso: spent(100), pct: null }] } };
    expect(currentWeek(account, 300)).toMatchObject({ pct: 40, fresh: 80, cost: 2, sessions: 3, start: 100, end: 300 });
    expect(pastWeeks(account).map((point) => [point.pct, point.fresh])).toEqual([[30, 60], [null, 100]]);
    expect(currentWeek({ ...account, comparar: undefined }, 300).fresh).toBe(5);
    expect(pastWeeks({ ...account, comparar: undefined })).toEqual([]);
  });

  it('o rendimento compara tokens por 1% e a média ignora a semana sem %', () => {
    expect(yieldPerPct(week(40, 80))).toBe(2);
    expect(yieldPerPct(week(0.5, 80))).toBeNull();
    const avg = averageWeek([week(30, 60), week(null, 100)]);
    expect([avg?.pct, avg?.fresh]).toEqual([30, 80]);
    expect(averageWeek([week(30, 60)])).toBeNull();
  });

  it('a média é a última opção, e só existe com duas semanas', () => {
    const list = [week(30, 60), week(20, 100)];
    expect(weekPickCount(list)).toBe(3);
    expect(weekAt(list, 2).point?.fresh).toBe(80);
    expect(weekAt([week(30, 60)], 5)).toMatchObject({ pick: 0, point: { fresh: 60 } });
    expect(weekAt([], 0).point).toBeNull();
  });

  it('diz que o limite rendeu menos quando cada 1% trouxe bem menos tokens', () => {
    const verdict = weekVerdict(week(50, 4e6), week(38, 4.6e6), 'na semana passada');
    expect(verdict.ratio).toBeLessThan(-10);
    expect(verdict.sentence).toContain('rendeu 34% menos');
    expect(weekVerdict(week(50, 4e6), week(null, 4e6), 'na semana passada').ratio).toBeNull();
  });
});
