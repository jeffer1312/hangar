import { intlLocale } from './i18n';
import type { CostsWeekAccount, CostsWeekSpent } from './types';
import { summedWeek } from './weekLimit';
import * as m from './paraglide/messages';

/** Uma semana até o mesmo ponto: a % (só com leitura guardada) e o uso somado entre as máquinas. */
export interface WeekPoint {
  pct: number | null;
  fresh: number;
  cost: number;
  sessions: number;
  subagents: number;
  start: number;
  end: number;
}

function pointOf(use: CostsWeekSpent, pct: number | null, start: number, end: number): WeekPoint {
  return {
    pct,
    fresh: use.input + use.cache_write + use.output,
    cost: use.cost_input + use.cost_output + use.cost_cache_write + use.cost_cache_read,
    sessions: use.sessions ?? 0,
    subagents: use.subagents ?? 0,
    start,
    end,
  };
}

/** As semanas anteriores, da passada para a mais antiga; vazio quando o servidor não manda a comparação. */
export function pastWeeks(account: CostsWeekAccount): WeekPoint[] {
  return (account.comparar?.semanas ?? []).map((week) => pointOf(week.uso, week.pct ?? null, week.inicio_ts, week.ate_ts));
}

export function currentWeek(account: CostsWeekAccount, now: number): WeekPoint {
  return pointOf(account.comparar?.atual ?? account.uso, summedWeek(account).pct, account.inicio_ts, now);
}

/** A média das semanas que existem. Com alguma % lida, só das que têm leitura: tokens e % das mesmas semanas, senão o
 *  rendimento por 1% dividiria o uso de quatro semanas pela % de uma. Uma semana só não faz média. */
export function averageWeek(list: WeekPoint[]): WeekPoint | null {
  if (list.length < 2) return null;
  const known = list.filter((point) => point.pct !== null);
  const base = known.length ? known : list;
  const mean = (pick: (point: WeekPoint) => number) => base.reduce((sum, point) => sum + pick(point), 0) / base.length;
  return {
    pct: known.length ? mean((point) => point.pct!) : null,
    fresh: mean((point) => point.fresh),
    cost: mean((point) => point.cost),
    sessions: mean((point) => point.sessions),
    subagents: mean((point) => point.subagents),
    start: list[0].start,
    end: list[0].end,
  };
}

/** Tokens novos por 1% do limite: o quanto a cota rendeu. Abaixo de 1% não diz nada. */
export const yieldPerPct = (point: WeekPoint) => point.pct !== null && point.pct >= 1 ? point.fresh / point.pct : null;

/** Variação relativa em %, ou nada quando a base é zero. */
export const relativeChange = (now: number, before: number) => before > 0 ? (now - before) / before * 100 : null;

export function signedNumber(value: number): string {
  const sign = value >= 0.5 ? '+' : value <= -0.5 ? '−' : '';
  return `${sign}${Math.abs(value).toLocaleString(intlLocale(), { maximumFractionDigits: 0 })}`;
}

/** As opções de comparação: cada semana anterior e, com duas ou mais, a média (o último índice). */
export function weekPickCount(list: WeekPoint[]): number {
  return list.length + (list.length >= 2 ? 1 : 0);
}

export function weekAt(list: WeekPoint[], pick: number): { pick: number; point: WeekPoint | null } {
  if (!list.length) return { pick: 0, point: null };
  const clamped = Math.min(pick, weekPickCount(list) - 1);
  return { pick: clamped, point: list[clamped] ?? averageWeek(list) };
}

export function weekPickLabel(pick: number, count: number): string {
  if (pick === 0) return m.custos_semana_passada();
  return pick < count ? m.custos_semana_ha({ n: pick + 1 }) : m.custos_semana_media({ n: count });
}

/** A semana comparada dentro de uma frase: "na semana passada", "há 2 semanas". */
export function weekPickPhrase(pick: number, count: number): string {
  if (pick === 0) return m.custos_semana_frase_passada();
  return pick < count ? m.custos_semana_frase_ha({ n: pick + 1 }) : m.custos_semana_frase_media({ n: count });
}

export interface WeekVerdict {
  mine: number | null;
  theirs: number | null;
  /** Quanto o rendimento de cada 1% mudou, em %; nada sem a % das duas semanas. */
  ratio: number | null;
  sentence: string;
}

/** Se mudou o uso ou o que o limite rende: a conclusão que abre o cartão. */
export function weekVerdict(current: WeekPoint, other: WeekPoint, phrase: string): WeekVerdict {
  const change = relativeChange(current.fresh, other.fresh);
  const variacao = change === null ? '—' : `${signedNumber(change)}%`;
  const mine = yieldPerPct(current);
  const theirs = yieldPerPct(other);
  if (mine === null || theirs === null) return { mine, theirs, ratio: null, sentence: m.custos_semana_veredito_sem_pct({ rotulo: phrase, variacao }) };
  const ratio = (mine / theirs - 1) * 100;
  const n = Math.abs(ratio).toLocaleString(intlLocale(), { maximumFractionDigits: 0 });
  const sentence = ratio < -10 ? m.custos_semana_veredito_menos({ rotulo: phrase, n, variacao })
    : ratio > 10 ? m.custos_semana_veredito_mais({ rotulo: phrase, n, variacao })
      : m.custos_semana_veredito_igual({ rotulo: phrase, variacao });
  return { mine, theirs, ratio, sentence };
}

export type LimitUnit = 'tokens' | 'cost';

export interface LimitRow {
  account: CostsWeekAccount;
  point: WeekPoint;
  hit: number | null;
  value: number;
  perPct: number | null;
}

/** Abaixo desta diferença por 1%, as contas "renderam parecido". */
export const LIMIT_SIMILAR_PCT = 10;

export const limitWeekCount = (accounts: CostsWeekAccount[]) => Math.max(0, ...accounts.map((account) => account.limite?.length ?? 0));

/** Provedores diferentes contam tokens cada um do seu jeito: entre eles só o dólar compara. */
export const limitUnit = (accounts: CostsWeekAccount[], unit: LimitUnit): LimitUnit =>
  new Set(accounts.map((account) => account.provedor)).size > 1 ? 'cost' : unit;

/** Cada conta na semana `week` dela (0 = a atual), até bater 100%. */
export function limitRows(accounts: CostsWeekAccount[], week: number, unit: LimitUnit): LimitRow[] {
  return accounts.flatMap((account) => {
    const limit = account.limite?.[week];
    if (!limit) return [];
    const point = pointOf(limit.uso, limit.pct, limit.inicio_ts, limit.ate_ts);
    const value = unit === 'tokens' ? point.fresh : point.cost;
    // Em dinheiro, uso de modelo sem preço deixaria a conta parecer render menos: fica fora da conclusão.
    const priced = unit === 'tokens' || !(limit.uso.unpriced ?? 0);
    return [{ account, point, hit: limit.bateu_ts, value, perPct: priced && limit.pct !== null && limit.pct >= 1 ? value / limit.pct : null }];
  });
}

export type LimitVerdict = { kind: 'similar'; diff: number } | { kind: 'less'; row: LimitRow; diff: number };

/** A conta que menos rendeu por 1% contra a que mais rendeu; nada com menos de duas contas com a %. */
export function limitVerdict(rows: LimitRow[]): LimitVerdict | null {
  const known = rows.filter((row) => row.perPct !== null && row.perPct > 0).sort((a, b) => b.perPct! - a.perPct!);
  if (known.length < 2) return null;
  const worst = known.at(-1)!;
  const diff = (1 - worst.perPct! / known[0].perPct!) * 100;
  return diff < LIMIT_SIMILAR_PCT ? { kind: 'similar', diff } : { kind: 'less', row: worst, diff };
}
