import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { configureLocale, localeAtual } from './i18n';
import type { CostsWeekAccount, CostsWeekLimit, CostsWeekSpent } from './types';
import { getLocale, overwriteGetLocale } from './paraglide/runtime';
import { averageWeek, currentWeek, limitRows, limitUnit, limitVerdict, limitWeekCount, pastWeeks, weekAt, weekPickCount, weekVerdict, yieldPerPct, type WeekPoint } from './weekCompare';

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
    expect([avg?.pct, avg?.fresh]).toEqual([30, 60]);
    const blind = averageWeek([week(null, 60), week(null, 100)]);
    expect([blind?.pct, blind?.fresh]).toEqual([null, 80]);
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

const limit = (pct: number | null, fresh: number, cost = 0, bateu: number | null = null): CostsWeekLimit => ({ inicio_ts: 0, ate_ts: 100, bateu_ts: bateu, pct, uso: spent(fresh, cost) });
const limited = (id: string, provedor: string, weeks: CostsWeekLimit[] | undefined): CostsWeekAccount => ({ id, label: id, provedor, pct: 0, inicio_ts: 0, reset_ts: 0, lido_ts: null, uso: spent(0), limite: weeks });

describe('limite das contas', () => {
  it('cada conta entra com a semana pedida: tokens novos sem o cache lido, ou o custo, e quanto rendeu cada 1%', () => {
    const full = limited('full', 'claude', [{ ...limit(100, 0, 4, 90), uso: { ...spent(100, 4), output: 20, cache_write: 30 } }]);
    const low = limited('low', 'claude', [limit(0.5, 80), limit(20, 60)]);
    const old = limited('old', 'claude', undefined);
    const tokens = limitRows([full, low, old], 0, 'tokens');
    expect(tokens.map((row) => [row.account.id, row.value, row.perPct, row.hit])).toEqual([['full', 150, 1.5, 90], ['low', 80, null, null]]);
    expect(limitRows([full, low], 0, 'cost').map((row) => [row.value, row.perPct])).toEqual([[4, 0.04], [0, null]]);
    expect(limitRows([full, low], 1, 'tokens').map((row) => [row.account.id, row.perPct])).toEqual([['low', 3]]);
    expect(limitRows([limited('unknown', 'claude', [limit(null, 50)])], 0, 'tokens')[0].perPct).toBeNull();
  });

  it('as semanas oferecidas são as da conta com mais histórico, e nenhuma em servidor antigo', () => {
    expect(limitWeekCount([limited('a', 'claude', [limit(10, 1)]), limited('b', 'claude', [limit(10, 1), limit(20, 2), limit(30, 3)])])).toBe(3);
    expect(limitWeekCount([limited('old', 'claude', undefined)])).toBe(0);
    expect(limitWeekCount([])).toBe(0);
  });

  it('provedores diferentes só se comparam em dólar', () => {
    const claude = limited('a', 'claude', [limit(10, 1)]);
    expect(limitUnit([claude, limited('b', 'claude', [limit(10, 1)])], 'tokens')).toBe('tokens');
    expect(limitUnit([claude, limited('c', 'codex', [limit(10, 1)])], 'tokens')).toBe('cost');
    expect(limitUnit([claude], 'cost')).toBe('cost');
  });

  it('abaixo de 10% de diferença por 1% renderam parecido; acima, aponta a conta que rendeu menos', () => {
    const rows = (...weeks: CostsWeekLimit[]) => limitRows(weeks.map((week, index) => limited(`account-${index}`, 'claude', [week])), 0, 'tokens');
    const similar = limitVerdict(rows(limit(50, 100), limit(50, 95)));
    expect(similar?.kind).toBe('similar');
    expect(similar?.diff).toBeCloseTo(5);
    const less = limitVerdict(rows(limit(50, 100), limit(50, 50), limit(50, 89)));
    expect(less?.kind).toBe('less');
    expect(less?.diff).toBeCloseTo(50);
    expect(less?.kind === 'less' && less.row.account.id).toBe('account-1');
    expect(limitVerdict(rows(limit(50, 100), limit(null, 50), limit(0.5, 10)))).toBeNull();
  });
});
