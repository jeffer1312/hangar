import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { configureLocale, localeAtual } from './i18n';
import type { CostsWeekAccount } from './types';
import { getLocale, overwriteGetLocale } from './paraglide/runtime';
import { currentWeek } from './weekCompare';
import { DAY, cashFormatter, friendlyCount, shareText, spendRows, summedWeek, tokensText, weekDayPct, weekPace, weekReset, weekSeries } from './weekLimit';

const previous = [localeAtual(), getLocale()] as const;
beforeEach(() => { configureLocale({ getLocale: () => 'pt' }); overwriteGetLocale(() => 'pt'); });
afterEach(() => { configureLocale({ getLocale: () => previous[0] }); overwriteGetLocale(() => previous[1]); });

const now = 1_000 * DAY;
const account = (patch: Partial<CostsWeekAccount> = {}): CostsWeekAccount => ({ id: 'a', label: '', provedor: 'claude', pct: 70, inicio_ts: now - 2.5 * DAY, reset_ts: now + 4.5 * DAY, lido_ts: now,
  uso: { input: 30e3, output: 12.9e6, cache_write: 123.7e6, cache_read: 3.1e9, cost_input: 0.2, cost_output: 264, cost_cache_write: 921, cost_cache_read: 655 }, ...patch });

describe('limite semanal', () => {
  it('escreve contagens por extenso, com "de tokens" só em milhão e bilhão', () => {
    expect(friendlyCount(430).text).toBe('430');
    expect(tokensText(30_000)).toBe('30 mil tokens');
    expect(friendlyCount(1.8e6).text).toBe('1,8 milhão');
    expect(tokensText(123.7e6)).toBe('123,7 milhões de tokens');
    expect(friendlyCount(3.1e9).text).toBe('3,1 bilhões');
    expect(friendlyCount(999_700).text).toBe('1 milhão');
  });
  it('reais sem centavos a partir de 100 e parte menor que 1% por extenso', () => {
    expect(cashFormatter(5)(1000).replace(/\s/g, ' ')).toBe('R$ 5.000');
    expect(cashFormatter(null)(1.5)).toBe('US$ 1,50');
    expect(shareText(0.004)).toBe('menos de 1%');
    expect(shareText(0)).toBe('0%');
  });
  it('separa os quatro tipos, tira o vazio e ordena pelo custo', () => {
    const { total, rows } = spendRows({ ...account().uso, input: 0, cost_input: 0 });
    expect(total).toBe(264 + 921 + 655);
    expect(rows.map((row) => row.kind)).toEqual(['cache_write', 'cache_read', 'output']);
  });
  it('prevê quando acaba antes de renovar, ou o % na renovação', () => {
    const fast = weekPace(account(), now);
    expect(fast.rate).toBeCloseTo(28);
    expect(fast.full! - now).toBeCloseTo(30 / 28 * DAY);
    expect(fast.final).toBeNull();
    const slow = weekPace(account({ pct: 10 }), now);
    expect(slow).toMatchObject({ full: null, final: Math.round(10 + 4 * 4.5) });
    expect(weekPace(account({ inicio_ts: now - 1800 }), now).rate).toBeNull();
    expect(weekPace(account({ pct: 0 }), now).rate).toBeNull();
    // Leitura velha: a data sai da leitura, não de agora.
    const stale = weekPace(account({ lido_ts: now - 0.25 * DAY, inicio_ts: now - 2.75 * DAY }), now);
    expect(stale.full! - (now - 0.25 * DAY)).toBeCloseTo(30 / 28 * DAY);
    // Leitura velha com a previsão já vencida: nunca antes de agora.
    expect(weekPace(account({ pct: 90, lido_ts: now - 2 * DAY, inicio_ts: now - 5 * DAY }), now).full).toBe(now);
  });
  it('com reset dado, o ritmo recomeça e a semana soma o antes e o depois', () => {
    const start = now - 4 * DAY;
    const week = account({ inicio_ts: start, reset_ts: start + 7 * DAY, lido_ts: now, pct: 20, history: [[start + DAY, 60], [start + 3 * DAY, 0]], resets: [[start + 3 * DAY, 99, 0]] });
    expect(weekPace(week, now)).toEqual({ rate: 20, full: null, final: 80 });
    // A primeira leitura depois do reset já tinha uso: ele não entra no ritmo.
    expect(weekPace({ ...week, resets: [[start + 3 * DAY, 99, 15]] }, now)).toEqual({ rate: 5, full: null, final: 35 });
    expect(weekReset(week)).toEqual({ ts: start + 3 * DAY, before: 99, after: 20 });
    expect(weekReset(account())).toBeNull();
    const summed = summedWeek(week);
    expect(summed.pct).toBe(119);
    expect(summed.history).toEqual([[start + DAY, 60], [start + 3 * DAY, 99]]);
    expect(summedWeek(summed).pct).toBe(119);
    expect(currentWeek(week, now).pct).toBe(119);  });
  it('separa a % por dia, atravessa o reset dado e cala o dia sem leitura', () => {
    // Dia e hora em UTC-3, o fuso em que o relatório separa os dias.
    const at = (day: number, hour: number) => Date.UTC(2026, 11, day, hour + 3) / 1000;
    const week = (patch: Partial<CostsWeekAccount>) => account({ inicio_ts: at(20, 6), reset_ts: at(27, 6), ...patch });
    const days = weekDayPct(week({ lido_ts: at(22, 6), pct: 58, history: [[at(20, 14), 20], [at(21, 0), 30], [at(21, 12), 40], [at(22, 0), 50]] }), at(22, 7));
    expect([...days]).toEqual([['2026-12-20', 30], ['2026-12-21', 20], ['2026-12-22', 8]]);
    const reset = weekDayPct(week({ lido_ts: at(21, 9), pct: 5, history: [[at(20, 14), 60], [at(21, 0), 90], [at(21, 6), 100], [at(21, 7), 0]] }), at(21, 9));
    expect(reset.get('2026-12-21')).toBe(15);
    // O servidor já avisou do reset: a soma dele não entra duas vezes.
    const told = weekDayPct(week({ lido_ts: at(21, 9), pct: 5, history: [[at(20, 14), 60], [at(21, 0), 90], [at(21, 6), 100], [at(21, 7), 0]], resets: [[at(21, 7), 100, 0]] }), at(21, 9));
    expect(told.get('2026-12-21')).toBe(15);
    const off = weekDayPct(week({ lido_ts: at(22, 6), pct: 50, history: [[at(20, 14), 20], [at(21, 0), 30]] }), at(22, 6));
    expect([...off.keys()]).toEqual(['2026-12-20']);
    // O provedor baixou o número sem zerar a cota: só os 2 pontos de depois são gasto.
    const fixed = weekDayPct(week({ lido_ts: at(20, 18), pct: 52, history: [[at(20, 10), 60], [at(20, 14), 50]] }), at(20, 18));
    expect(fixed.get('2026-12-20')).toBe(62);
    const late = weekDayPct(week({ lido_ts: at(20, 23), pct: 30, history: [[at(20, 19), 12]] }), at(20, 23));
    expect([...late]).toEqual([['2026-12-20', 30]]);
    const stale = weekDayPct(week({ lido_ts: at(21, 9), pct: 40, history: [[at(20, 14), 20], [at(21, 0), 30]] }), at(21, 20));
    expect([...stale.keys()]).toEqual(['2026-12-20']);
  });
  it('curva começa em 0 no início da semana e termina no ponto atual', () => {
    const start = now - 2.5 * DAY;
    expect(weekSeries(account({ history: [[start + DAY, 30]] }), now)).toEqual({ sparse: true, points: [[start, 0], [now, 70]] });
    expect(weekSeries(account({ history: [[start + DAY, 30], [start + 2 * DAY, 50], [now + 10, 99]] }), now).points).toEqual([[start, 0], [start + DAY, 30], [start + 2 * DAY, 50], [now, 70]]);
  });
});
