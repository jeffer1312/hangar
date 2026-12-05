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

export interface WeekPace {
  /** % por dia; null com menos de 1 h de semana ou nada usado. */
  rate: number | null;
  /** Quando chega a 100%, se for antes de renovar. */
  full: number | null;
  /** % previsto na renovação, quando não acaba antes. */
  final: number | null;
}

/** A previsão parte da leitura, não de agora: a % é a daquele instante, e uma leitura velha deslocaria a data. */
export function weekPace(account: CostsWeekAccount, now: number): WeekPace {
  const read = account.lido_ts ?? now;
  const elapsed = read - account.inicio_ts;
  if (elapsed < 3600 || account.pct <= 0) return { rate: null, full: null, final: null };
  const rate = account.pct / (elapsed / DAY);
  // Leitura velha com ritmo alto daria uma data já passada: o mais cedo é agora.
  const full = Math.max(now, read + Math.max(0, 100 - account.pct) / rate * DAY);
  if (full < account.reset_ts) return { rate, full, final: null };
  return { rate, full: null, final: Math.round(account.pct + rate * Math.max(0, account.reset_ts - read) / DAY) };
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
