// Bancada de agentes (`/api/bench`, só do dono) no celular, que acompanha, para e decide sobre o agente pausado: leitura
// tolerante das respostas e do evento `bench` da lista, e as frases do veredito e do andamento.
import { apiFetchForServer } from './api';
import { intlLocale, localeAtual } from './i18n';
import type { Server } from './servers';
import { count, isObj, list, num, obj, oneOf, str, strs, textOrJson, type Obj } from './benchRead';
import * as m from './paraglide/messages';

export type BenchRunState = 'running' | 'stopping' | 'interrupted' | 'stopped' | 'done' | 'unknown';
export type BenchVerdictKind = 'tie' | 'exact' | 'win' | 'none';
export type BenchExecState = 'queue' | 'running' | 'done' | 'failed' | 'unknown';
/** `counted`: tudo votado e os nomes ainda escondidos. */
export type BenchDuelStage = 'creating' | 'voting' | 'counted' | 'revealed';
export type BenchRequestStage = 'creating' | 'choosing' | 'revealed';
export type BenchRequestChoice = 'answer' | 'tie' | 'none';

/** `harness`, `effort` e `mean_pct` faltam em rodada ou servidor antigo. */
export interface BenchCompetitor { id: string; name: string; harness: string | null; effort: string | null; mean_pct?: number | null }
/** `session`: a conversa aberta agora para a tarefa. */
export interface BenchRunning { exec_id: string; case: string; competitor: string; since_ts: number | null; session: string | null }
/** Agente que não conseguiu iniciar: as tarefas dele esperam o dono decidir e não viram nota zero. */
export interface BenchPaused { competitor: string; reason: string; since_ts: number | null }
export interface BenchRunSummary {
  run_id: string; created_ts: number; suite_name: string; suite_path: string; state: BenchRunState;
  /** Duelo de layout ou pedido livre: sem nota, custo nem conjunto de tarefas. Ausente na comparação. */
  kind?: 'duel' | 'request';
  /** `done` conta tudo que terminou, com ou sem nota; `failed` é a parte dele sem nota. */
  total: number; done: number; failed: number; running: BenchRunning[]; cost_usd: number; estimate_usd: number | null;
  /** Parte do gasto não tem preço conhecido: `cost_usd` é o mínimo. */
  cost_partial?: boolean;
  competitors: BenchCompetitor[]; cases: number; env: string; error: string | null;
  paused: BenchPaused[];
  /** Agentes que o dono tirou no meio: o que já fizeram continua valendo. */
  dropped: string[];
  /** Parada pelo teto de gasto: só o Continuar do desktop, com teto novo, a faz andar. */
  capped: boolean;
  /** `undefined`: o servidor não manda o veredito no resumo; `null`: ainda sem base para comparar. */
  verdict?: BenchVerdict | null;
}
/** Um duelo na lista: `asks` são os títulos dos pedidos. Não diz quem fez o quê. */
export interface BenchDuelSummary {
  run_id: string; created_ts: number; phase: BenchRunState; stage: BenchDuelStage; asks: string[]; agents: number;
  pages_done: number; pages_total: number; voted: number; total: number;
}
/** Um pedido livre na lista. `picked`: a escolha, com o nome só quando ela foi de uma resposta. */
export interface BenchRequestSummary {
  run_id: string; created_ts: number; phase: BenchRunState; stage: BenchRequestStage; title: string; agents: number; answers_done: number;
  picked: { choice: BenchRequestChoice; name: string; harness: string } | null;
}
export interface BenchSuite { path: string; name: string; cases: number; front: number; back: number }
export interface BenchOverview {
  active: BenchRunSummary | null;
  /** A interrompida que nenhuma rodada seguiu, com o motivo; o Continuar é do desktop, menos quando ela só espera um agente pausado. */
  interrupted: BenchRunSummary | null;
  runs: BenchRunSummary[]; suites: BenchSuite[];
  /** Ausente: servidor de antes do duelo. */
  duels?: BenchDuelSummary[];
  /** Ausente: servidor de antes do pedido livre. */
  requests?: BenchRequestSummary[];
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
/** `duel`: a última gravação de votos; revisão nova manda reler aquele duelo. */
export interface BenchEvent {
  active: BenchRunSummary | null; finished: { run_id: string; state: BenchRunState } | null; available: boolean;
  duel?: { run_id: string; revision: number };
}

const RUN_STATES = ['running', 'stopping', 'interrupted', 'stopped', 'done'] as const;
const RUN_KINDS = ['duel', 'request'] as const;
const DUEL_STAGES = ['creating', 'voting', 'counted', 'revealed'] as const;
const REQUEST_STAGES = ['creating', 'choosing', 'revealed'] as const;
const REQUEST_CHOICES = ['answer', 'tie', 'none'] as const;
const EXEC_STATES = ['queue', 'running', 'done', 'failed'] as const;

export const readRunState = (v: unknown): BenchRunState => oneOf(v, RUN_STATES, 'unknown');
export const readDuelStage = (v: unknown): BenchDuelStage => oneOf(v, DUEL_STAGES, 'creating');
export const readRequestStage = (v: unknown): BenchRequestStage => oneOf(v, REQUEST_STAGES, 'creating');
export const readRequestChoice = (v: unknown): BenchRequestChoice | null => (REQUEST_CHOICES.includes(v as BenchRequestChoice) ? (v as BenchRequestChoice) : null);

/** Ainda é a rodada ativa do servidor: andando ou parando. A interrompida espera o dono. */
export const benchRunActive = (state: BenchRunState) => state === 'running' || state === 'stopping';

function summary(o: Obj): BenchRunSummary {
  const kind = RUN_KINDS.find((k) => k === o.kind);
  return {
    run_id: str(o.run_id), created_ts: num(o.created_ts) ?? 0, suite_name: str(o.suite_name), suite_path: str(o.suite_path),
    ...(kind ? { kind } : {}),
    state: readRunState(o.state), total: count(o.total), done: count(o.done), failed: count(o.failed),
    running: list(o.running, (r) => ({ exec_id: str(r.exec_id), case: str(r.case), competitor: str(r.competitor), since_ts: num(r.since_ts), session: str(r.session) || null })),
    cost_usd: num(o.cost_usd) ?? 0, cost_partial: o.cost_partial === true, estimate_usd: num(o.estimate_usd),
    competitors: list(o.competitors, (c) => ({ id: str(c.id), name: str(c.name), harness: str(c.harness) || null, effort: str(c.effort) || null, ...('mean_pct' in c ? { mean_pct: num(c.mean_pct) } : {}) })),
    cases: count(o.cases), env: str(o.env), error: textOrJson(o.error),
    paused: list(o.paused, (p) => ({ competitor: str(p.competitor), reason: str(p.reason), since_ts: num(p.since_ts) })).filter((p) => p.competitor),
    dropped: strs(o.dropped), capped: o.capped === true,
    ...('verdict' in o ? { verdict: verdict(o.verdict) } : {}),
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

function requestSummary(o: Obj): BenchRequestSummary {
  const stage = readRequestStage(o.stage);
  const picked = obj(o.picked);
  const choice = readRequestChoice(picked.choice);
  return {
    run_id: str(o.run_id), created_ts: num(o.created_ts) ?? 0, phase: readRunState(o.phase), stage, title: str(o.title),
    agents: count(o.agents), answers_done: count(o.answers_done),
    picked: stage === 'revealed' && choice ? { choice, name: str(picked.name), harness: str(picked.harness) } : null,
  };
}

export function parseBenchOverview(raw: unknown): BenchOverview {
  const o = obj(raw);
  return {
    active: activeSummary(o.active), interrupted: optionalSummary(o.interrupted), runs: list(o.runs, summary),
    suites: list(o.suites, (s) => ({ path: str(s.path), name: str(s.name), cases: count(s.cases), front: count(s.front), back: count(s.back) })),
    ...(Array.isArray(o.duels) ? { duels: list(o.duels, (d) => ({
      run_id: str(d.run_id), created_ts: num(d.created_ts) ?? 0, phase: readRunState(d.phase), stage: readDuelStage(d.stage), asks: strs(d.asks),
      agents: count(d.agents), pages_done: count(d.pages_done), pages_total: count(d.pages_total), voted: count(d.voted), total: count(d.total),
    })).filter((d) => d.run_id) } : {}),
    ...(Array.isArray(o.requests) ? { requests: list(o.requests, requestSummary).filter((r) => r.run_id) } : {}),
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
    ? { run_id: str(raw.finished.run_id), state: readRunState(raw.finished.state) } : null;
  const duel = isObj(raw.duel) && str(raw.duel.run_id) ? { duel: { run_id: str(raw.duel.run_id), revision: count(raw.duel.revision) } } : {};
  // Servidor sem o campo não tem a bancada.
  return { active: activeSummary(raw.active), finished, available: raw.available === true, ...duel };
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

const post = (server: Server, path: string) => apiFetchForServer<unknown>(server, `${BASE}/runs/${path}`, { method: 'POST' }, SLOW_MS).then(() => undefined);
export const stopBenchRun = (server: Server, runId: string) => post(server, `${encodeURIComponent(runId)}/stop`);
/** Tira a pausa do agente: as tarefas dele voltam à fila. */
export const retryBenchCompetitor = (server: Server, runId: string, competitor: string) =>
  post(server, `${encodeURIComponent(runId)}/competitors/${encodeURIComponent(competitor)}/retry`);
/** Segue sem o agente: o que ele não fez sai do total, o que já fez continua valendo. */
export const dropBenchCompetitor = (server: Server, runId: string, competitor: string) =>
  post(server, `${encodeURIComponent(runId)}/competitors/${encodeURIComponent(competitor)}/drop`);

// ── Números e frases.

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
/** `partial`: parte do gasto não tem preço conhecido, e o valor é o mínimo. */
export const benchCost = (usd: number, partial = false) => (partial ? m.bench_mobile_cost_at_least({ valor: benchUsd(usd) }) : benchUsd(usd));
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

/** "1 tarefa" ou "12 tarefas". */
export const benchTasks = (n: number) => (n === 1 ? m.bench_mobile_task_one() : m.bench_mobile_task_many({ n: String(n) }));
/** "1 pedido" ou "5 pedidos" do duelo. */
export const benchDuelAsks = (n: number) => (n === 1 ? m.native_bench_duel_asks_one : m.native_bench_duel_asks_many)({ count: String(n) });
export const benchDuelPagesReady = (done: number, total: number) => m.native_bench_duel_pages_ready({ n: String(done), total: String(total) });
/** "1 de 36 pronta" ou "2 de 36 prontas". */
export const benchReady = (done: number, total: number) => {
  const params = { feitas: String(done), total: String(total) };
  return done === 1 ? m.bench_mobile_ready_one(params) : m.bench_mobile_ready_many(params);
};
const EFFORTS = new Map<string, () => string>(Object.entries({
  low: m.reasoning_level_low, medium: m.reasoning_level_medium, high: m.reasoning_level_high,
  xhigh: m.reasoning_level_xhigh, max: m.reasoning_level_max, ultra: m.reasoning_level_ultra,
}));
/** "Alto"; nível desconhecido sai como veio. */
export const benchEffortName = (level: string) => EFFORTS.get(level)?.() ?? level;
/** "esforço alto". */
export const benchEffort = (level: string | null) => (level ? m.bench_mobile_effort({ nivel: EFFORTS.has(level) ? benchEffortName(level).toLowerCase() : level }) : '');

/** Hoje, só a hora; noutro dia, dia, mês e hora. */
export function benchWhen(ts: number, now = new Date()): string {
  const at = new Date(ts * 1000);
  const time = at.toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' });
  if (at.toDateString() === now.toDateString()) return m.bench_mobile_today({ hora: time });
  return `${at.toLocaleDateString(intlLocale(), { day: '2-digit', month: '2-digit' })} ${time}`;
}

/** "Beta custou metade." e "Alfa terminou antes.": só o que é claro o bastante para dizer. */
function advantages(v: BenchVerdict, name: (id: string) => string): { cost: string | null; time: string | null } {
  // O servidor manda o custo somado; a frase compara por tarefa.
  const perTask = (cost: number | null, total: number) => (cost !== null && cost > 0 ? (total > 0 ? cost / total : cost) : null);
  const [ca, cb] = [perTask(v.cost_a, v.total_a), perTask(v.cost_b, v.total_b)];
  let cost: string | null = null;
  if (ca !== null && cb !== null && ca !== cb) {
    const nome = name(ca < cb ? v.a : v.b);
    const ratio = Math.min(ca, cb) / Math.max(ca, cb);
    const less = Math.round((1 - ratio) * 100);
    if (ratio >= 0.44 && ratio <= 0.56) cost = m.bench_mobile_verdict_half({ nome });
    else if (less >= 1) cost = m.bench_mobile_verdict_less({ nome, n: String(less) });
  }
  const [ta, tb] = [v.time_a, v.time_b];
  const sooner = ta !== null && ta > 0 && tb !== null && tb > 0 && Math.abs(ta - tb) / Math.max(ta, tb) >= 0.1;
  return { cost, time: sooner ? m.bench_mobile_verdict_sooner({ nome: name(ta < tb ? v.a : v.b) }) : null };
}

const winner = (v: BenchVerdict) => (v.diff < 0 ? v.b : v.a);

export interface BenchVerdictText { win: boolean; head: string; why: string[] }

/** A frase do veredito e o porquê. Vitória só quando o servidor diz `win`; empate nunca nomeia quem foi melhor.
 *  `agents`: com mais de dois, o porquê diz quais dois foram comparados. */
export function benchVerdictText(v: BenchVerdict, name: (id: string) => string, agents = 2): BenchVerdictText {
  // O servidor decide a vitória antes de arredondar a diferença e põe o vencedor em `a`: `diff` 0 ainda é vitória.
  const win = v.kind === 'win';
  if (v.kind === 'none') return { win, head: m.bench_mobile_verdict_none(), why: [m.bench_mobile_why_none()] };
  const tasks = benchTasks(v.n_paired);
  const { cost, time } = advantages(v, name);
  const head = [win ? m.bench_mobile_line_win({ nome: name(winner(v)) }) + '.' : m.bench_mobile_verdict_tie(), cost, time].filter(Boolean).join(' ');
  const why: string[] = [];
  if (agents > 2) why.push(m.bench_mobile_why_pair({ a: name(v.a), b: name(v.b) }));
  // O número escrito decide o plural: "0 pontos", "1 ponto", "2,5 pontos".
  const n = benchPoints(Math.abs(v.diff));
  const points = n === '1' ? m.bench_mobile_points_one() : m.bench_mobile_points_many({ n });
  if (v.kind === 'exact') why.push(m.bench_mobile_why_exact({ tasks }));
  else if (!win) why.push(v.n_paired < 2 ? m.bench_mobile_why_few({ tasks }) : m.bench_mobile_why_tie({ points, tasks }));
  else if (n !== '0') why.push(m.bench_mobile_why_win({ points, tasks }));
  for (const [id, missing] of [[v.a, v.total_a - v.graded_a], [v.b, v.total_b - v.graded_b]] as const) {
    if (missing > 0) why.push(m.bench_mobile_why_ungraded({ nome: name(id), tasks: benchTasks(missing) }));
  }
  return { win, head, why };
}

/** O resultado numa linha, para a lista de comparações; `null` quando o servidor não manda o veredito no resumo. */
export function benchRunLine(run: BenchRunSummary): { title: string; detail: string | null } | null {
  if (run.state === 'stopped') return { title: m.bench_mobile_stopped(), detail: benchReady(run.done, run.total) };
  if (run.competitors.length === 1) {
    const mean = run.competitors[0].mean_pct;
    if (mean === undefined) return null;
    return { title: mean === null ? m.bench_mobile_no_grade() : benchPct(mean), detail: m.bench_mobile_alone() };
  }
  const v = run.verdict;
  if (v === undefined) return null;
  if (!v || v.kind === 'none') return { title: m.bench_mobile_line_none(), detail: null };
  const name = (id: string) => benchCompetitorName(run, id);
  const scores = m.bench_mobile_line_scores({ a: name(v.a), b: name(v.b), nota_a: benchPct(v.mean_a), nota_b: benchPct(v.mean_b) });
  const { cost } = advantages(v, name);
  return { title: v.kind === 'win' ? m.bench_mobile_line_win({ nome: name(winner(v)) }) : m.bench_mobile_line_tie(), detail: cost ? `${scores}. ${cost}` : scores };
}

/** A nota da execução que terminou com nota; a que caiu não tem. */
const graded = (e: BenchExec) => (e.state === 'done' ? e.pct : null);
const mean = (values: number[]) => (values.length ? values.reduce((s, v) => s + v, 0) / values.length : null);
/** A nota das repetições como o servidor: somada em décimos inteiros e arredondada a uma casa, para a tarefa
 * que ele dá por igual não aparecer entre as diferentes. */
const meanTenths = (values: number[]) => {
  const tenths = mean(values.map((v) => Math.round(v * 10)));
  return tenths === null ? null : Math.round(tenths) / 10;
};

/** Os agentes da rodada na ordem dela; sem a lista, na ordem em que aparecem nas execuções. */
export function benchCompetitorIds(detail: BenchRunDetail): string[] {
  const ids = detail.summary.competitors.map((c) => c.id);
  for (const e of detail.execs) if (!ids.includes(e.competitor)) ids.push(e.competitor);
  return ids;
}

/** As repetições de um agente numa tarefa numa célula só, como o relatório do servidor: a nota é a média das que têm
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

/** Um cartão por agente: nota média, custo e tempo por tarefa e quantas tiveram nota; as repetições de uma tarefa contam
 * juntas. */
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

export interface BenchCaseRow { info: BenchCaseInfo; cells: (BenchExec | null)[]; suspect: boolean }
/** `none`: ninguém teve nota ou só um dos agentes chegou a fazer. */
export interface BenchCaseGroups { differ: BenchCaseRow[]; same: BenchCaseRow[]; none: BenchCaseRow[] }

/** As tarefas com a nota de cada agente, separadas entre as que ficaram diferentes e as iguais. Tarefa em que um teve nota
 *  e outro caiu conta como diferente; a que um agente nem chegou a fazer não entra na conta por ele. */
export function benchCaseGroups(detail: BenchRunDetail, ids: string[]): BenchCaseGroups {
  const cases = [...detail.cases];
  for (const e of detail.execs) if (!cases.some((c) => c.case === e.case)) cases.push({ case: e.case, title: '', repo: '', category: null });
  const groups: BenchCaseGroups = { differ: [], same: [], none: [] };
  // Dentro das diferentes, primeiro as que têm nota de todos.
  const dropped: BenchCaseRow[] = [];
  for (const info of cases.sort((p, q) => (p.case < q.case ? -1 : p.case > q.case ? 1 : 0))) {
    const row = { info, cells: ids.map((id) => benchMergedExec(detail, info.case, id)), suspect: detail.suspect.includes(info.case) };
    const finished = row.cells.filter((e): e is BenchExec => !!e && (e.state === 'done' || e.state === 'failed'));
    const grades = finished.map(graded).filter((pct): pct is number => pct !== null);
    if (finished.length < 2 || !grades.length) groups.none.push(row);
    else if (grades.length < finished.length) dropped.push(row);
    else (grades.every((pct) => pct === grades[0]) ? groups.same : groups.differ).push(row);
  }
  groups.differ.push(...dropped);
  return groups;
}

/** Segundos que faltam: o tempo médio das que terminaram vezes o que resta, dividido por quem trabalha ao mesmo tempo. O
 *  relógio desde o começo não serve, porque conta o tempo em que a comparação ficou parada. `null` sem o que medir. */
export function benchTimeLeft(run: BenchRunSummary, execs: BenchExec[], nowSeconds: number): number | null {
  const took = execs.flatMap((e) => (e.state === 'done' && e.agent_s !== null ? [e.agent_s] : []));
  const each = mean(took);
  if (run.state !== 'running' || each === null || !run.running.length) return null;
  // As de quem saiu o servidor já tirou do total.
  const waits = (id: string) => run.paused.some((p) => p.competitor === id);
  const held = execs.filter((e) => e.state === 'queue' && waits(e.competitor)).length;
  const queued = Math.max(0, run.total - run.done - run.running.length - held);
  const working = run.running.reduce((sum, r) => sum + Math.max(0, each - (r.since_ts === null ? 0 : nowSeconds - r.since_ts)), 0);
  return (queued * each + working) / run.running.length;
}

export interface BenchLiveText { done: number; total: number; progress: number; ready: string; left: string | null; spent: string; failed: string | null }

/** O andamento em poucas linhas: "13 de 24 prontas", o que falta, o gasto contra o previsto e o que ficou sem nota. */
export function benchLiveText(run: BenchRunSummary, execs: BenchExec[], nowSeconds: number): BenchLiveText {
  const estimate = run.estimate_usd !== null && run.estimate_usd >= 0.005 ? run.estimate_usd : null;
  const left = benchTimeLeft(run, execs, nowSeconds);
  const spent = benchCost(run.cost_usd, run.cost_partial);
  return {
    done: run.done, total: run.total, progress: run.total > 0 ? Math.min(1, run.done / run.total) : 0,
    ready: run.kind === 'duel' ? benchDuelPagesReady(run.done, run.total) : benchReady(run.done, run.total),
    left: left === null ? null : left < 60 ? m.bench_mobile_left_under_min() : m.bench_mobile_left({ tempo: benchElapsed(left) }),
    // O servidor não diz o gasto do duelo nem do pedido antes da escolha: "US$ 0,00" seria mentira.
    spent: run.kind ? '' : estimate === null ? m.bench_mobile_spent_only({ gasto: spent })
      : m.bench_mobile_spent({ gasto: spent, previsto: benchUsd(estimate) }),
    failed: run.failed === 0 ? null : run.failed === 1 ? m.bench_mobile_failed_one() : m.bench_mobile_failed_many({ n: String(run.failed) }),
  };
}
