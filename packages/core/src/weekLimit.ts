import { intlLocale } from './i18n';
import type { CostsWeekAccount, CostsWeekSpent } from './types';
import * as m from './paraglide/messages';

export const DAY = 86400;

const num = (value: number, digits = 0) => value.toLocaleString(intlLocale(), { maximumFractionDigits: digits });

/** Contagem por extenso curto: "430", "30 mil", "1,8 milhão", "3,1 bilhões". */
export function friendlyCount(value: number): { text: string; large: boolean } {
  const n = Math.round(value);
  if (n < 1000) return { text: num(n), large: false };
  if (Math.round(n / 1e3) < 1000) return { text: m.custos_limite_num_mil({ n: num(n / 1e3) }), large: false };
  const millions = Math.round(n / 1e5) / 10;
  if (millions < 1000) return { text: millions < 2 ? m.custos_limite_num_milhao({ n: num(millions, 1) }) : m.custos_limite_num_milhoes({ n: num(millions, 1) }), large: true };
  const billions = Math.round(n / 1e8) / 10;
  return { text: billions < 2 ? m.custos_limite_num_bilhao({ n: num(billions, 1) }) : m.custos_limite_num_bilhoes({ n: num(billions, 1) }), large: true };
}

export function tokensText(value: number): string {
  const count = friendlyCount(value);
  return count.large ? m.custos_limite_tokens_de({ n: count.text }) : m.custos_limite_tokens({ n: count.text });
}

/** Preço de API em USD; com taxa, em reais. Sem centavos a partir de 100. */
export function cashFormatter(rate: number | null): (usd: number) => string {
  return (usd) => {
    const value = rate ? usd * rate : usd;
    const digits = Math.abs(value) >= 100 ? 0 : 2;
    return `${rate ? 'R$' : 'US$'} ${value.toLocaleString(intlLocale(), { minimumFractionDigits: digits, maximumFractionDigits: digits })}`;
  };
}

export const shareText = (share: number) => share > 0 && share < 0.01 ? m.custos_limite_menos_1() : `${Math.round(share * 100)}%`;

export type SpendKind = 'cache_write' | 'cache_read' | 'input' | 'output';
export interface SpendRow { kind: SpendKind; output: boolean; tokens: number; cost: number; share: number }

/** Os quatro tipos de token com a parte de cada um no custo; tipo sem token fica de fora. */
export function spendRows(use: CostsWeekSpent): { total: number; rows: SpendRow[] } {
  const rows = ([
    ['cache_write', false, use.cache_write, use.cost_cache_write],
    ['cache_read', false, use.cache_read, use.cost_cache_read],
    ['input', false, use.input, use.cost_input],
    ['output', true, use.output, use.cost_output],
  ] as const).filter(([, , tokens]) => tokens > 0);
  const total = rows.reduce((sum, [, , , cost]) => sum + cost, 0);
  return { total, rows: rows.map(([kind, output, tokens, cost]) => ({ kind, output, tokens, cost, share: total > 0 ? cost / total : 0 }))
    .sort((a, b) => b.cost - a.cost) };
}

/** A semana com o gasto de antes de cada reset dado somado: passa de 100%, na mesma medida do uso em tokens e dinheiro. */
export function summedWeek(account: CostsWeekAccount): CostsWeekAccount {
  const resets = account.resets ?? [];
  if (!resets.length) return account;
  const before = (until: number) => resets.reduce((sum, [ts, pct]) => ts <= until ? sum + pct : sum, 0);
  return { ...account, resets: [], pct: account.pct + before(Infinity), history: account.history?.map(([ts, pct]) => [ts, pct + before(ts)]) };
}

export interface WeekReset {
  /** Quando foi o último reset dado da semana. */
  ts: number;
  /** Quanto da % somada foi antes dele e quanto foi depois. */
  before: number;
  after: number;
}

export function weekReset(account: CostsWeekAccount): WeekReset | null {
  const last = account.resets?.at(-1);
  return last ? { ts: last[0], before: account.resets!.reduce((sum, [, pct]) => sum + pct, 0), after: account.pct } : null;
}

export interface WeekPace {
  /** % por dia; null com menos de 1 h de semana (ou de reset dado) ou nada usado. */
  rate: number | null;
  /** Quando chega a 100%, se for antes de renovar. */
  full: number | null;
  /** % previsto na renovação, quando não acaba antes. */
  final: number | null;
}

/** A previsão parte da leitura, não de agora: a % é a daquele instante, e uma leitura velha deslocaria a data. Com reset
 *  dado, o ritmo conta da primeira leitura depois dele, que pode já trazer uso. */
export function weekPace(account: CostsWeekAccount, now: number): WeekPace {
  const read = account.lido_ts ?? now;
  const [since, , base] = account.resets?.at(-1) ?? [account.inicio_ts, 0, 0];
  const elapsed = read - since;
  if (elapsed < 3600 || account.pct <= base) return { rate: null, full: null, final: null };
  const rate = (account.pct - base) / (elapsed / DAY);
  // Leitura velha com ritmo alto daria uma data já passada: o mais cedo é agora.
  const full = Math.max(now, read + Math.max(0, 100 - account.pct) / rate * DAY);
  if (full < account.reset_ts) return { rate, full, final: null };
  return { rate, full: null, final: Math.round(account.pct + rate * Math.max(0, account.reset_ts - read) / DAY) };
}

/** Queda até esta entre duas leituras é oscilação. */
const RESET_DROP = 3;
/** Entre leituras mais longe que isto (máquina desligada) não dá para dizer a % de um instante. */
const GAP = 12 * 3600;
/** Leitura mais velha que isto não vale pelo resto do dia. */
const STALE = 2 * 3600;
/** O relatório de custos agrupa os dias em UTC-3, em qualquer aparelho (`LOCAL_OFFSET_S` em `hangar-costs`). */
const REPORT_OFFSET = -3 * 3600;

/** Quantos pontos da cota foram em cada dia do relatório (`AAAA-MM-DD`); dia sem leitura perto de uma das pontas fica de
 *  fora. Mesma conta de `day_shares` no desktop nativo. */
export function weekDayPct(raw: CostsWeekAccount, now: number): Map<string, number> {
  const account = summedWeek(raw);
  const start = account.inicio_ts;
  const read = account.lido_ts ?? now;
  const points: [number, number][] = [[start, 0], ...(account.history ?? []).filter(([ts]) => ts > start && ts < read), [read, account.pct]];
  let base = 0;
  const spent = points.map(([ts, pct], index): [number, number] => {
    const before = points[index - 1]?.[1] ?? 0;
    // Menos da metade é a cota zerada (reset dado); queda menor é o provedor corrigindo o número, sem gasto novo.
    if (before - pct > RESET_DROP) base += pct < before / 2 ? before : before - pct;
    return [ts, base + pct];
  });
  const at = (ts: number): number | null => {
    const next = spent.findIndex(([t]) => t >= ts);
    if (next <= 0) return next === 0 ? spent[0][1] : null;
    const [[t0, p0], [t1, p1]] = [spent[next - 1], spent[next]];
    return t1 - t0 > GAP ? null : p0 + (p1 - p0) * (ts - t0) / (t1 - t0);
  };
  const out = new Map<string, number>();
  for (let from = start; from < read;) {
    const day = Math.floor((from + REPORT_OFFSET) / DAY);
    const midnight = (day + 1) * DAY - REPORT_OFFSET;
    const to = Math.min(read, midnight);
    const [a, b] = [at(from), at(to)];
    if (a !== null && b !== null && Math.min(now, midnight) - to <= STALE) out.set(new Date(day * DAY * 1000).toISOString().slice(0, 10), Math.max(0, b - a));
    from = to;
  }
  return out;
}

/** Pontos [ts, pct] da curva: o início da semana em 0, as leituras e o ponto atual. */
export function weekSeries(account: CostsWeekAccount, now: number): { points: [number, number][]; sparse: boolean } {
  const current = account.lido_ts ?? now;
  const history = account.history ?? [];
  const sparse = history.length < 2;
  // O servidor manda o histórico em ordem.
  const read = sparse ? [] : history.filter(([ts]) => ts >= account.inicio_ts && ts < current);
  const start: [number, number][] = read[0]?.[0] === account.inicio_ts ? [] : [[account.inicio_ts, 0]];
  return { points: [...start, ...read, [current, account.pct]], sparse };
}
