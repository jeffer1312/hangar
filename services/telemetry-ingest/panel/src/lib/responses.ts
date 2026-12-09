// Cada resposta do agente (turn_finished e turn_tokens): modelo com versão, como terminou e tokens, só do que foi medido.
import type { Summary } from "./types";

type Row = Summary["by_dims"][number];
const measured = (v: unknown): v is string => typeof v === "string" && v !== "" && v !== "unavailable";

// Versões novas (opus-5-5) e o nome sem versão das máquinas antigas (opus) contam juntos na abertura da sessão.
export const modelFamily = (m: string) => m.replace(/^(opus|sonnet|haiku|fable)-\d+(?:-\d+)*$/, "$1");

export interface ModelRow { provider: string; model: string; total: number; efforts: Map<string, number> }

export function turnModels(rows: Row[]): ModelRow[] {
  const map = new Map<string, ModelRow>();
  for (const c of rows) {
    const d = c.dims ?? {};
    if (c.event !== "turn_finished" || !measured(d.model)) continue;
    const provider = typeof d.provider === "string" ? d.provider : "other";
    const key = provider + "|" + d.model;
    const m = map.get(key) ?? map.set(key, { provider, model: d.model, total: 0, efforts: new Map() }).get(key)!;
    const effort = measured(d.effort) ? d.effort : "unavailable";
    m.total += c.count;
    m.efforts.set(effort, (m.efforts.get(effort) ?? 0) + c.count);
  }
  return [...map.values()].sort((x, y) => y.total - x.total);
}

export const OUTCOMES = ["completed", "interrupted", "failed"] as const;
export type Outcome = (typeof OUTCOMES)[number];
export interface OutcomeRow { provider: string; total: number; counts: Record<Outcome, number> }

export function outcomes(rows: Row[]): OutcomeRow[] {
  const map = new Map<string, OutcomeRow>();
  for (const c of rows) {
    const d = c.dims ?? {};
    if (c.event !== "turn_finished" || !(OUTCOMES as readonly string[]).includes(d.outcome as string)) continue;
    const provider = typeof d.provider === "string" ? d.provider : "other";
    const r = map.get(provider) ?? map.set(provider, { provider, total: 0, counts: { completed: 0, interrupted: 0, failed: 0 } }).get(provider)!;
    r.counts[d.outcome as Outcome] += c.count;
    r.total += c.count;
  }
  return [...map.values()].sort((x, y) => y.total - x.total);
}

export const TOKEN_BANDS = ["0", "lt1k", "lt10k", "lt100k", "lt1m", "lt10m", "ge10m"];
export const TOKEN_BAND_LABEL: Record<string, string> = { "0": "nenhum", lt1k: "até 1 mil", lt10k: "até 10 mil", lt100k: "até 100 mil", lt1m: "até 1 milhão",
  lt10m: "até 10 milhões", ge10m: "10 milhões ou mais" };
export const TOKEN_KINDS = ["input", "cache_read", "cache_write", "output", "reasoning"] as const;
export type TokenKind = (typeof TOKEN_KINDS)[number];
export const TOKEN_KIND_LABEL: Record<TokenKind, string> = { input: "entrada", cache_read: "cache lido", cache_write: "cache criado", output: "saída",
  reasoning: "raciocínio" };
export interface TokenRow { provider: string; model: string; responses: number; typical: Partial<Record<TokenKind, string>> }

// A faixa onde fica metade das respostas do modelo, por tipo de token; tipo que o agente não grava fica de fora.
export function tokens(rows: Row[]): TokenRow[] {
  const map = new Map<string, { provider: string; model: string; kinds: Map<TokenKind, Map<string, number>> }>();
  for (const c of rows) {
    const d = c.dims ?? {};
    if (c.event !== "turn_tokens" || !measured(d.model) || !TOKEN_BANDS.includes(d.band as string)
      || !(TOKEN_KINDS as readonly string[]).includes(d.kind as string)) continue;
    const provider = typeof d.provider === "string" ? d.provider : "other";
    const key = provider + "|" + d.model;
    const m = map.get(key) ?? map.set(key, { provider, model: d.model, kinds: new Map() }).get(key)!;
    const bands = m.kinds.get(d.kind as TokenKind) ?? m.kinds.set(d.kind as TokenKind, new Map()).get(d.kind as TokenKind)!;
    bands.set(d.band as string, (bands.get(d.band as string) ?? 0) + c.count);
  }
  return [...map.values()].map(m => {
    const typical: Partial<Record<TokenKind, string>> = {};
    let responses = 0;
    for (const [kind, bands] of m.kinds) {
      const total = [...bands.values()].reduce((s, n) => s + n, 0);
      responses = Math.max(responses, total);
      let seen = 0;
      for (const b of TOKEN_BANDS) { seen += bands.get(b) ?? 0; if (seen >= total / 2) { typical[kind] = b; break; } }
    }
    return { provider: m.provider, model: m.model, responses, typical };
  }).sort((x, y) => y.responses - x.responses);
}
