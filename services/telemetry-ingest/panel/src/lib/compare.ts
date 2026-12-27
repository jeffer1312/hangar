// Contas que viram frase no Início: só afirmam o que o dado sustenta. Sem alias de import: o teste roda direto no node.
import { pct0, quantity } from "./format.ts";

// Dias fechados contra os mesmos dias antes: hoje, pela metade, faria tudo parecer em queda.
// Sem dado desde o começo do trecho anterior não há comparação.
export function periodChange(rows: { day: string; value: number }[], days: number, firstDay: string | undefined, today = new Date().toISOString().slice(0, 10)): number | null {
  const closed = rows.filter(r => r.day < today), now = closed.slice(-days), before = closed.slice(-2 * days, -days);
  if (before.length < days || !firstDay || firstDay > before[0].day) return null;
  const sum = (xs: typeof rows) => xs.reduce((n, x) => n + x.value, 0), base = sum(before);
  return base ? sum(now) / base - 1 : null;
}

export interface Use { value: number; failed: number }
// Com menos usos que isto, uma falha só já viraria "100%".
const MIN_USES = 20;
export const failRate = (t: Use) => (t.value >= MIN_USES ? t.failed / t.value : null);
export const byFailRate = (a: Use, b: Use) => (failRate(b) ?? 0) - (failRate(a) ?? 0);
export function failNote(t: Use) {
  const rate = failRate(t);
  if (!t.failed) return null;
  if (rate === null) return quantity(t.failed, "falhou", "falharam");
  return (rate < 0.01 ? "menos de 1%" : pct0.format(rate)) + " falhou";
}
