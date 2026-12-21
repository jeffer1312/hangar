// Bancada de agentes (`/api/bench`, só do dono) no celular, que só acompanha: leitura tolerante das respostas e do
// evento `bench` da lista, e as frases do veredito e do andamento, as mesmas do desktop nativo (bench_page).
import { apiFetchForServer } from './api';
import { localeAtual } from './i18n';
import type { Server } from './servers';
import * as m from './paraglide/messages';

export type BenchRunState = 'running' | 'stopping' | 'interrupted' | 'stopped' | 'done' | 'unknown';
export type BenchVerdictKind = 'tie' | 'exact' | 'win' | 'none';
export type BenchExecState = 'queue' | 'running' | 'done' | 'failed' | 'unknown';
export type BenchCategory = 'all' | 'front' | 'back';

export interface BenchCompetitor { id: string; name: string }
export interface BenchRunning { exec_id: string; case: string; competitor: string; since_ts: number | null }
export interface BenchRunSummary {
  run_id: string; created_ts: number; suite_name: string; suite_path: string; state: BenchRunState;
  total: number; done: number; failed: number; running: BenchRunning[]; cost_usd: number; estimate_usd: number | null;
  competitors: BenchCompetitor[]; cases: number; env: string; error: string | null;
}
export interface BenchSuite { path: string; name: string; cases: number; front: number; back: number }
export interface BenchOverview {
  active: BenchRunSummary | null;
  /** A interrompida que nenhuma rodada seguiu, com o motivo; o Continuar é do desktop. */
  interrupted: BenchRunSummary | null;
  runs: BenchRunSummary[]; suites: BenchSuite[];
}
export interface BenchVerdict {
  kind: BenchVerdictKind; a: string; b: string; mean_a: number; mean_b: number; diff: number; margin: number;
  n_paired: number; differ: number; graded_a: number; total_a: number; graded_b: number; total_b: number;
  cost_a: number | null; cost_b: number | null; time_a: number | null; time_b: number | null;
}
export interface BenchVerdicts { all: BenchVerdict | null; front: BenchVerdict | null; back: BenchVerdict | null }
export interface BenchExec {
  exec_id: string; case: string; competitor: string; state: BenchExecState; pct: number | null; ok: number | null; total: number | null;
  regressions: number; cost_usd: number | null; agent_s: number | null;
}
export interface BenchCaseInfo { case: string; title: string; repo: string; category: string | null }
export interface BenchHoldoutRow { id: string; name: string; mean_pct: number | null; graded: number; executions: number }
export interface BenchHoldout { cases: number; competitors: BenchHoldoutRow[] }
export interface BenchRunDetail {
  summary: BenchRunSummary; verdict: BenchVerdicts; execs: BenchExec[]; cases: BenchCaseInfo[];
  /** Casos em que todos os que tiveram nota erraram os mesmos testes. */
  suspect: string[]; holdout: BenchHoldout | null;
}
export interface BenchReviewItem { case: string; test: string; title: string; repo: string; category: string | null; failed_by: string[] }
export interface BenchSuiteCases { suite: { path: string; name: string }; run_id: string | null; review: BenchReviewItem[] }
export interface BenchHiddenFile { path: string; text: string; truncated: boolean }
export interface BenchCaseDetail { id: string; prompt: string; interface: string | null; hidden: BenchHiddenFile[] }
/** O evento `bench` da lista do dono: a rodada ativa e o último fim desde que o servidor subiu. */
/** `available`: a bancada já tem uso no servidor; só então a página, a busca e a dica dela aparecem. */
export interface BenchEvent { active: BenchRunSummary | null; finished: { run_id: string; state: BenchRunState } | null; available: boolean }

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => !!v && typeof v === 'object' && !Array.isArray(v);
const obj = (v: unknown): Obj => (isObj(v) ? v : {});
const str = (v: unknown) => (typeof v === 'string' ? v : '');
const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
/** Número ou lista: a lista conta pelo tamanho. */
const count = (v: unknown) => (Array.isArray(v) ? v.length : Math.max(0, Math.round(num(v) ?? 0)));
const strs = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : []);
/** Item que não é objeto fica de fora; campo ausente ou de outro tipo vira o padrão. */
const list = <T>(v: unknown, read: (o: Obj) => T): T[] => (Array.isArray(v) ? v.filter(isObj).map(read) : []);
/** Texto, ou o objeto em JSON: o motivo de uma falha não some por vir num formato inesperado. */
const textOrJson = (v: unknown) => (v == null ? null : typeof v === 'string' ? v || null : JSON.stringify(v));
const oneOf = <T extends string>(v: unknown, options: readonly T[], fallback: T): T => (options.includes(v as T) ? (v as T) : fallback);

const RUN_STATES = ['running', 'stopping', 'interrupted', 'stopped', 'done'] as const;
const EXEC_STATES = ['queue', 'running', 'done', 'failed'] as const;

/** Ainda é a rodada ativa do servidor: andando ou parando. A interrompida espera o Continuar do desktop. */
export const benchRunActive = (state: BenchRunState) => state === 'running' || state === 'stopping';

function summary(o: Obj): BenchRunSummary {
  return {
    run_id: str(o.run_id), created_ts: num(o.created_ts) ?? 0, suite_name: str(o.suite_name), suite_path: str(o.suite_path),
    state: oneOf(o.state, RUN_STATES, 'unknown'), total: count(o.total), done: count(o.done), failed: count(o.failed),
    running: list(o.running, (r) => ({ exec_id: str(r.exec_id), case: str(r.case), competitor: str(r.competitor), since_ts: num(r.since_ts) })),
    cost_usd: num(o.cost_usd) ?? 0, estimate_usd: num(o.estimate_usd),
    competitors: list(o.competitors, (c) => ({ id: str(c.id), name: str(c.name) })),
    cases: count(o.cases), env: str(o.env), error: textOrJson(o.error),
  };
}
const optionalSummary = (v: unknown) => (isObj(v) ? summary(v) : null);
/** A rodada ativa, como no desktop: só a que anda ou para. */
const activeSummary = (v: unknown) => { const run = optionalSummary(v); return run && benchRunActive(run.state) ? run : null; };

function verdict(v: unknown): BenchVerdict | null {
  if (!isObj(v)) return null;
  return {
    kind: oneOf(v.kind, ['tie', 'exact', 'win'] as const, 'none'), a: str(v.a), b: str(v.b),
    mean_a: num(v.mean_a) ?? 0, mean_b: num(v.mean_b) ?? 0, diff: num(v.diff) ?? 0, margin: num(v.margin) ?? 0,
    n_paired: count(v.n_paired), differ: count(v.differ), graded_a: count(v.graded_a), total_a: count(v.total_a),
    graded_b: count(v.graded_b), total_b: count(v.total_b), cost_a: num(v.cost_a), cost_b: num(v.cost_b), time_a: num(v.time_a), time_b: num(v.time_b),
  };
}

export function parseBenchOverview(raw: unknown): BenchOverview {
  const o = obj(raw);
  return {
    active: activeSummary(o.active), interrupted: optionalSummary(o.interrupted), runs: list(o.runs, summary),
    suites: list(o.suites, (s) => ({ path: str(s.path), name: str(s.name), cases: count(s.cases), front: count(s.front), back: count(s.back) })),
  };
}

export function parseBenchRunDetail(raw: unknown): BenchRunDetail {
  const o = obj(raw);
  const verdicts = obj(o.verdict);
  const holdout = isObj(o.holdout) ? {
    cases: count(o.holdout.cases),
    competitors: list(o.holdout.competitors, (r) => ({ id: str(r.id), name: str(r.name), mean_pct: num(r.mean_pct), graded: count(r.graded), executions: count(r.executions) })),
  } : null;
  return {
    summary: summary(obj(o.summary)),
    verdict: { all: verdict(verdicts.all), front: verdict(verdicts.front), back: verdict(verdicts.back) },
    execs: list(o.execs, (e) => ({
      exec_id: str(e.exec_id), case: str(e.case), competitor: str(e.competitor), state: oneOf(e.state, EXEC_STATES, 'unknown'),
      pct: num(e.pct), ok: num(e.ok), total: num(e.total), regressions: count(e.regressions), cost_usd: num(e.cost_usd), agent_s: num(e.agent_s),
    })),
    cases: list(o.cases, (c) => ({ case: str(c.case), title: str(c.title), repo: str(c.repo), category: str(c.category) || null })),
    suspect: list(obj(o.report).suspect_tests, (s) => ({ case: str(s.case), tests: strs(s.tests) })).filter((s) => s.case && s.tests.length).map((s) => s.case),
    holdout,
  };
}

export function parseBenchSuiteCases(raw: unknown): BenchSuiteCases {
  const o = obj(raw);
  const suite = obj(o.suite);
  return {
    suite: { path: str(suite.path), name: str(suite.name) },
    run_id: str(obj(o.run).run_id) || null,
    review: list(o.review, (r) => ({
      case: str(r.case), test: str(r.test), title: str(r.title), repo: str(r.repo), category: str(r.category) || null, failed_by: strs(r.failed_by),
    })).filter((r) => r.case && r.test),
  };
}

export function parseBenchCaseDetail(raw: unknown): BenchCaseDetail {
  const o = obj(raw);
  return {
    id: str(o.id), prompt: str(o.prompt), interface: str(o.interface) || null,
    hidden: list(o.hidden, (h) => ({ path: str(h.path), text: str(h.text), truncated: h.truncated === true })),
  };
}

/** `null`: quadro que não é JSON de objeto; o último lido fica. */
export function parseBenchEvent(data: string): BenchEvent | null {
  let raw: unknown;
  try { raw = JSON.parse(data); } catch { return null; }
  if (!isObj(raw)) return null;
  const finished = isObj(raw.finished) && str(raw.finished.run_id)
    ? { run_id: str(raw.finished.run_id), state: oneOf(raw.finished.state, RUN_STATES, 'unknown') } : null;
  // Servidor sem o campo não tem a bancada.
  return { active: activeSummary(raw.active), finished, available: raw.available === true };
}

const BASE = '/api/bench';
// Ler a rodada e os casos percorre os registros em disco: mais folga que o prazo padrão.
const SLOW_MS = 20000;
const query = (params: Record<string, string>) => Object.entries(params).map(([k, v]) => `${k}=${encodeURIComponent(v)}`).join('&');

export const getBenchOverview = (server: Server) => apiFetchForServer<unknown>(server, `${BASE}/overview`, undefined, SLOW_MS).then(parseBenchOverview);
export const getBenchRun = (server: Server, runId: string) =>
  apiFetchForServer<unknown>(server, `${BASE}/runs/${encodeURIComponent(runId)}`, undefined, SLOW_MS).then(parseBenchRunDetail);
export const getBenchSuiteCases = (server: Server, suite: string) =>
  apiFetchForServer<unknown>(server, `${BASE}/suites/cases?${query({ suite })}`, undefined, SLOW_MS).then(parseBenchSuiteCases);
export const getBenchCase = (server: Server, suite: string, id: string) =>
  apiFetchForServer<unknown>(server, `${BASE}/suites/case?${query({ suite, case: id })}`).then(parseBenchCaseDetail);

// ── Números e frases, como `result.rs` e `live.rs` do nativo.

function decimal(value: number, places: number): string {
  const text = value.toFixed(places);
  return localeAtual() === 'en' ? text : text.replace('.', ',');
}

/** "93,8" e "100": uma casa só quando ela existe. */
export function benchPoints(value: number): string {
  return Math.round(value * 10) % 10 === 0 ? String(Math.round(value)) : decimal(value, 1);
}
export const benchPct = (value: number) => `${benchPoints(value)}%`;
export const benchUsd = (value: number) => m.native_bench_usd({ valor: decimal(value, 2) });
export const benchMinutes = (seconds: number) => m.native_bench_minutes({ n: decimal(seconds / 60, 1) });

/** "12 min" ou "1 h 05 min". */
export function benchElapsed(seconds: number): string {
  const minutes = Math.floor(Math.max(0, seconds) / 60);
  if (minutes === 0) return m.native_bench_elapsed_under_min();
  if (minutes < 60) return m.native_bench_elapsed_min({ n: String(minutes) });
  return m.native_bench_elapsed_hours({ h: String(Math.floor(minutes / 60)), m: String(minutes % 60).padStart(2, '0') });
}

export function benchCompetitorName(run: Pick<BenchRunSummary, 'competitors'>, id: string): string {
  const found = run.competitors.find((c) => c.id === id);
  return found ? found.name || found.id : id;
}

export interface BenchChip { text: string; warn: boolean }
export interface BenchVerdictText { pill: string; win: boolean; head: string; body: string; trust: string; chips: BenchChip[] }

const SCOPE: Record<BenchCategory, () => string> = { all: () => '', front: m.native_bench_scope_front, back: m.native_bench_scope_back };

/** A frase do veredito. Vitória só quando o servidor diz `win`; empate diz que não dá para saber quem é melhor. */
export function benchVerdictText(v: BenchVerdict, name: (id: string) => string, category: BenchCategory = 'all'): BenchVerdictText {
  const [a, b] = [name(v.a), name(v.b)];
  const recorte = SCOPE[category]();
  const n = String(v.n_paired);
  const [pa, pb] = [benchPct(v.mean_a), benchPct(v.mean_b)];
  // O servidor decide a vitória antes de arredondar a diferença e põe o vencedor em `a`: `diff` 0 ainda é vitória.
  const win = v.kind === 'win';
  const scores = { a, b, nota_a: pa, nota_b: pb, recorte };
  let pill: string; let head: string; let body: string; let trust: string;
  if (v.kind === 'none') {
    [pill, head, body, trust] = [m.native_bench_pill_none(), m.native_bench_verdict_none_head(), m.native_bench_verdict_none_body({ recorte }), m.native_bench_trust_none()];
  } else if (v.kind === 'exact') {
    [pill, head, body, trust] = [m.native_bench_pill_tie(), m.native_bench_verdict_exact_head(),
      m.native_bench_verdict_exact_body({ a, b, n, recorte, nota: pa }), m.native_bench_trust_exact({ n })];
  } else if (win) {
    [pill, head, body, trust] = [m.native_bench_pill_win(), m.native_bench_verdict_win_head({ nome: v.diff < 0 ? b : a }),
      m.native_bench_verdict_scores(scores), m.native_bench_trust_win()];
  } else {
    // Com menos de dois casos comparados o servidor não calcula margem.
    trust = v.n_paired < 2 ? m.native_bench_trust_tie_few({ n }) : m.native_bench_trust_tie({ margem: benchPoints(v.margin) });
    if (v.differ === 1) trust += ` ${m.native_bench_trust_differ_one()}`;
    else if (v.differ > 1) trust += ` ${m.native_bench_trust_differ_many({ n: String(v.differ) })}`;
    [pill, head, body] = [m.native_bench_pill_tie(), m.native_bench_verdict_tie_head(), m.native_bench_verdict_scores_tie(scores)];
  }
  if (v.kind !== 'none') {
    // O servidor manda o custo somado no recorte; a frase compara por caso.
    const perCase = (cost: number | null, total: number) => (cost !== null && cost > 0 ? (total > 0 ? cost / total : cost) : null);
    const [ca, cb] = [perCase(v.cost_a, v.total_a), perCase(v.cost_b, v.total_b)];
    if (ca !== null && cb !== null && ca !== cb) {
      const [nome, low, high]: [string, number, number] = ca < cb ? [a, ca, cb] : [b, cb, ca];
      const ratio = low / high;
      const less = Math.round((1 - ratio) * 100);
      const pairs = { nome, barato: benchUsd(low), caro: benchUsd(high), n: String(less) };
      if (ratio <= 0.56) body += ` ${m.native_bench_verdict_cost_half(pairs)}`;
      else if (less >= 1) body += ` ${m.native_bench_verdict_cost_less(pairs)}`;
    }
    const [ta, tb] = [v.time_a, v.time_b];
    if (ta !== null && ta > 0 && tb !== null && tb > 0 && Math.abs(ta - tb) / Math.max(ta, tb) >= 0.1) {
      const [nome, quick, slow]: [string, number, number] = ta < tb ? [a, ta, tb] : [b, tb, ta];
      body += ` ${m.native_bench_verdict_time({ nome, rapido: benchMinutes(quick), lento: benchMinutes(slow) })}`;
    }
  }
  const chips: BenchChip[] = [];
  if (v.kind === 'exact') chips.push({ text: m.native_bench_chip_zero({ n }), warn: false });
  else if (v.kind !== 'none' && v.n_paired >= 2) {
    // O número escrito decide o plural: "0 pontos", "1 ponto", "2,5 pontos".
    const params = { d: benchPoints(Math.abs(v.diff)), n, m: benchPoints(v.margin) };
    chips.push({ text: params.d === '1' ? m.native_bench_chip_margin_one(params) : m.native_bench_chip_margin_many(params), warn: false });
  }
  if (v.kind !== 'none') chips.push({ text: m.native_bench_chip_same({ igual: String(Math.max(0, v.n_paired - v.differ)), n }), warn: false });
  for (const [nome, graded, total] of [[a, v.graded_a, v.total_a], [b, v.graded_b, v.total_b]] as const) {
    const missing = Math.max(0, total - graded);
    if (missing === 0) continue;
    const params = { nome, k: String(missing), n: String(graded) };
    chips.push({ text: missing === 1 ? m.native_bench_chip_ungraded_one(params) : m.native_bench_chip_ungraded_many(params), warn: true });
  }
  return { pill, win, head, body, trust, chips };
}

/** O veredito numa linha, para a lista: "Empate" e as duas notas. */
export function benchVerdictLine(v: BenchVerdict, name: (id: string) => string): { title: string; detail: string | null } {
  const [a, b] = [name(v.a), name(v.b)];
  const detail = v.kind === 'none' ? null : m.bench_mobile_line_scores({ a, b, nota_a: benchPct(v.mean_a), nota_b: benchPct(v.mean_b) });
  if (v.kind === 'win') return { title: m.bench_mobile_line_win({ nome: v.diff < 0 ? b : a }), detail };
  if (v.kind === 'exact') return { title: m.bench_mobile_line_exact(), detail };
  if (v.kind === 'none') return { title: m.bench_mobile_line_none(), detail };
  return { title: m.bench_mobile_line_tie(), detail };
}

/** A nota da execução que terminou com nota; a que caiu não tem. */
const graded = (e: BenchExec) => (e.state === 'done' ? e.pct : null);
const mean = (values: number[]) => (values.length ? values.reduce((s, v) => s + v, 0) / values.length : null);
/** A nota das repetições como o servidor: somada em décimos inteiros e arredondada a uma casa, para o caso que ele dá
 * por igual não aparecer em "Diferenças". */
const meanTenths = (values: number[]) => {
  const tenths = mean(values.map((v) => Math.round(v * 10)));
  return tenths === null ? null : Math.round(tenths) / 10;
};

/** Os competidores da rodada na ordem dela; sem a lista, na ordem em que aparecem nas execuções. */
export function benchCompetitorIds(detail: BenchRunDetail): string[] {
  const ids = detail.summary.competitors.map((c) => c.id);
  for (const e of detail.execs) if (!ids.includes(e.competitor)) ids.push(e.competitor);
  return ids;
}

/** As repetições de um competidor num caso numa célula só, como o relatório do servidor: a nota é a média das que têm
 * nota, as regressões a maior, o custo a soma e o tempo a média. Uma execução só fica como veio. */
export function benchMergedExec(detail: BenchRunDetail, kase: string, competitor: string): BenchExec | null {
  const runs = detail.execs.filter((e) => e.case === kase && e.competitor === competitor);
  if (runs.length <= 1) return runs[0] ?? null;
  const withGrade = runs.filter((e) => graded(e) !== null);
  const costs = runs.flatMap((e) => (e.cost_usd === null ? [] : [e.cost_usd]));
  return {
    ...(withGrade[0] ?? runs[0]),
    pct: meanTenths(withGrade.map((e) => graded(e)!)), ok: null, total: null,
    regressions: withGrade.reduce((worst, e) => Math.max(worst, e.regressions), 0),
    cost_usd: costs.length ? costs.reduce((s, c) => s + c, 0) : null,
    agent_s: mean(withGrade.flatMap((e) => (e.agent_s === null ? [] : [e.agent_s]))),
  };
}

export interface BenchCompetitorCard { id: string; mean: number | null; graded: number; execs: number; cost: number | null; time: number | null }

/** Um cartão por competidor: nota média, custo e tempo por caso e quantos casos tiveram nota; as repetições de um caso
 * contam juntas. */
export function benchCompetitorCards(detail: BenchRunDetail): BenchCompetitorCard[] {
  const cases = [...new Set(detail.execs.map((e) => e.case))];
  return benchCompetitorIds(detail).map((id) => {
    const mine = cases.flatMap((kase) => benchMergedExec(detail, kase, id) ?? []);
    const withGrade = mine.filter((e) => graded(e) !== null);
    return {
      id, execs: mine.length, graded: withGrade.length, mean: mean(withGrade.map((e) => graded(e)!)),
      cost: mean(mine.flatMap((e) => (e.cost_usd === null ? [] : [e.cost_usd]))),
      time: mean(withGrade.flatMap((e) => (e.agent_s === null ? [] : [e.agent_s]))),
    };
  });
}

export interface BenchCaseRow { info: BenchCaseInfo; cells: (BenchExec | null)[]; differs: boolean; suspect: boolean }

/** Os casos com a nota de cada competidor: primeiro os que diferem entre os dois primeiros, depois os sem nota, por fim os iguais. */
export function benchCaseRows(detail: BenchRunDetail, ids: string[]): BenchCaseRow[] {
  const cases = [...detail.cases];
  for (const e of detail.execs) if (!cases.some((c) => c.case === e.case)) cases.push({ case: e.case, title: '', repo: '', category: null });
  const rows = cases.map((info) => {
    const cells = ids.map((id) => benchMergedExec(detail, info.case, id));
    const [x, y] = [cells[0] ? graded(cells[0]) : null, cells[1] ? graded(cells[1]) : null];
    const order = x !== null && y !== null ? (x === y ? 2 : 0) : 1;
    return { order, row: { info, cells, differs: order !== 2, suspect: detail.suspect.includes(info.case) } };
  });
  rows.sort((p, q) => p.order - q.order || (p.row.info.case < q.row.info.case ? -1 : p.row.info.case > q.row.info.case ? 1 : 0));
  return rows.map((r) => r.row);
}

export interface BenchLiveText { finished: number; total: number; progress: number; line: string; spent: string; failed: string | null }

/** O andamento em poucas linhas: "13 de 24 · 50 min", o gasto contra o previsto e a execução que caiu. */
export function benchLiveText(run: BenchRunSummary, nowSeconds: number): BenchLiveText {
  const finished = run.done + run.failed;
  const estimate = run.estimate_usd !== null && run.estimate_usd >= 0.005 ? run.estimate_usd : null;
  return {
    finished, total: run.total, progress: run.total > 0 ? Math.min(1, finished / run.total) : 0,
    line: m.bench_mobile_progress({ feitas: String(finished), total: String(run.total), tempo: benchElapsed(nowSeconds - run.created_ts) }),
    spent: estimate === null ? m.bench_mobile_spent_only({ gasto: benchUsd(run.cost_usd) })
      : m.bench_mobile_spent({ gasto: benchUsd(run.cost_usd), previsto: benchUsd(estimate) }),
    failed: run.failed === 0 ? null : run.failed === 1 ? m.native_bench_live_failed_one() : m.native_bench_live_failed_many({ n: String(run.failed) }),
  };
}
