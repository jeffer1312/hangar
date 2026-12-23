import { beforeEach, describe, expect, it } from 'vitest';
import { overwriteGetLocale } from './paraglide/runtime';
import * as m from './paraglide/messages';
import {
  benchCaseGroups, benchCompetitorCards, benchDuelPagesReady, benchEffort, benchElapsed, benchLiveText, benchPoints, benchRunActive, benchRunLine, benchTimeLeft, benchUsd, benchVerdictText, benchWhen,
  parseBenchCaseDetail, parseBenchEvent, parseBenchOverview, parseBenchRunDetail, parseBenchSuiteCases, type BenchVerdict,
} from './bench';

beforeEach(() => overwriteGetLocale(() => 'pt'));

const name = (id: string) => (id === 'a' ? 'Alfa' : 'Beta');
const verdict = (kind: BenchVerdict['kind'], diff: number, extra: Partial<BenchVerdict> = {}): BenchVerdict => ({
  kind, a: 'a', b: 'b', mean_a: 80, mean_b: 80 - diff, diff, margin: 9, n_paired: 11, differ: 2, graded_a: 11, total_a: 12,
  graded_b: 12, total_b: 12, cost_a: 2, cost_b: 1, time_a: 300, time_b: 600, ...extra,
});

it('a interrompida não é ativa: espera o Continuar do desktop', () => {
  expect([benchRunActive('running'), benchRunActive('stopping'), benchRunActive('interrupted'), benchRunActive('done')]).toEqual([true, true, false, false]);
});

describe('leitura tolerante', () => {
  it('campo ausente ou de outro tipo vira o padrão e item que não é objeto sai', () => {
    const overview = parseBenchOverview({
      active: { run_id: 'r2', state: 'running', total: 4, done: '1', cases: ['c1', 'c2'], running: [{ exec_id: 'x', case: 'c1', competitor: 'a', since_ts: 10 }, 'junk'],
        competitors: [{ id: 'a', name: 'Alfa' }, 7], cost_usd: 1.5, estimate_usd: null, error: { code: 'boom' }, extra: true },
      runs: [{ run_id: 'r1', state: 'future-state' }, null],
      suites: 'nope',
    });
    expect(overview.active).toMatchObject({ run_id: 'r2', state: 'running', total: 4, done: 0, cases: 2, cost_usd: 1.5, estimate_usd: null, error: '{"code":"boom"}' });
    expect(overview.active!.running).toHaveLength(1);
    expect(overview.active!.competitors).toEqual([{ id: 'a', name: 'Alfa', harness: null, effort: null }]);
    // Servidor de antes do pausado: nada pausado nem fora, e sem dizer o veredito no resumo.
    expect([overview.active!.paused, overview.active!.dropped, overview.active!.verdict]).toEqual([[], [], undefined]);
    expect(overview.runs.map((r) => [r.run_id, r.state])).toEqual([['r1', 'unknown']]);
    expect(overview.suites).toEqual([]);
    expect(parseBenchOverview(null)).toEqual({ active: null, interrupted: null, runs: [], suites: [] });
  });

  it('agente pausado, tirado e o veredito no resumo', () => {
    const run = parseBenchOverview({ active: { run_id: 'r', state: 'running', competitors: [{ id: 'a', name: 'Alfa', harness: 'codex', effort: 'high', mean_pct: 81.5 }],
      running: [{ exec_id: 'x', case: 'c1', competitor: 'a', session: 'bench-x' }], paused: [{ competitor: 'b', reason: 'sem login', since_ts: 7 }, 'junk'],
      dropped: ['c', 3], verdict: null } }).active!;
    expect(run.competitors[0]).toEqual({ id: 'a', name: 'Alfa', harness: 'codex', effort: 'high', mean_pct: 81.5 });
    expect(run.running[0].session).toBe('bench-x');
    expect([run.paused, run.dropped, run.verdict]).toEqual([[{ competitor: 'b', reason: 'sem login', since_ts: 7 }], ['c'], null]);
  });

  it('o duelo vem marcado na rodada, com a lista dele à parte; servidor sem duelo não manda a lista', () => {
    const overview = parseBenchOverview({ runs: [{ run_id: 'r1', state: 'done' }, { run_id: 'r9', state: 'done', kind: 'duel' }, { run_id: 'r8', kind: 'future' }],
      duels: [{ run_id: 'r9', created_ts: 5, phase: 'done', stage: 'voting', asks: ['Painel', 3], agents: 4, pages_done: 4, pages_total: 4, voted: 1, total: 6 }, { stage: 'voting' }, null] });
    expect(overview.runs.map((r) => r.kind)).toEqual([undefined, 'duel', undefined]);
    expect(overview.duels).toEqual([{ run_id: 'r9', created_ts: 5, phase: 'done', stage: 'voting', asks: ['Painel'], agents: 4, pages_done: 4, pages_total: 4, voted: 1, total: 6 }]);
    expect(parseBenchOverview({ duels: [] }).duels).toEqual([]);
    expect(parseBenchOverview({}).duels).toBeUndefined();
  });

  it('o evento diz qual duelo mudou e em que revisão', () => {
    const event = (duel: unknown) => parseBenchEvent(JSON.stringify({ active: null, finished: null, available: true, duel }))?.duel;
    expect(event({ run_id: 'r9', revision: 7 })).toEqual({ run_id: 'r9', revision: 7 });
    expect([event(null), event({ revision: 7 })]).toEqual([undefined, undefined]);
  });

  it('a rodada traz os casos suspeitos só com teste, e o veredito ausente fica nulo', () => {
    const detail = parseBenchRunDetail({
      summary: { run_id: 'r1' }, verdict: { all: { kind: 'win', a: 'a', b: 'b', diff: 3 }, front: null },
      execs: [{ case: 'c1', competitor: 'a', state: 'done', pct: 90 }], cases: [{ case: 'c1', category: '' }],
      report: { suspect_tests: [{ case: 'c1', tests: ['t1'] }, { case: 'c2', tests: [] }] }, holdout: null,
    });
    expect(detail.verdict.all).toMatchObject({ kind: 'win', diff: 3, margin: 0, cost_a: null });
    expect(detail.verdict.front).toBeNull();
    expect(detail.cases[0].category).toBeNull();
    expect(detail.suspect).toEqual(['c1']);
  });

  it('o evento da lista, os casos para revisar e o caso aberto', () => {
    expect(parseBenchEvent('not json')).toBeNull();
    // Como o desktop: a ativa do evento só anda ou para; a interrompida vem do overview.
    expect(parseBenchEvent(JSON.stringify({ active: { run_id: 'r3', state: 'interrupted' }, finished: null }))).toEqual({ active: null, finished: null, available: false });
    expect(parseBenchEvent(JSON.stringify({ active: { run_id: 'r3', state: 'stopping' }, finished: null }))?.active?.state).toBe('stopping');
    const stuck = parseBenchOverview({ active: { run_id: 'r3', state: 'interrupted' }, interrupted: { run_id: 'r3', state: 'interrupted', error: 'teto' }, runs: [] });
    expect([stuck.active, stuck.interrupted?.run_id, stuck.interrupted?.error]).toEqual([null, 'r3', 'teto']);
    expect(parseBenchEvent('[]')).toBeNull();
    expect(parseBenchEvent(JSON.stringify({ active: null, finished: { run_id: 'r1', state: 'done' }, available: true })))
      .toEqual({ active: null, finished: { run_id: 'r1', state: 'done' }, available: true });
    expect(parseBenchEvent(JSON.stringify({ active: null, finished: null, available: 'sim' }))?.available).toBe(false);
    const cases = parseBenchSuiteCases({ suite: { path: '/s', name: 'Demo' }, run: { run_id: 'r1' },
      review: [{ case: 'c1', test: 'mod::t1', failed_by: ['Alfa', 3, 'Beta'] }, { case: 'c2' }] });
    expect(cases).toEqual({ suite: { path: '/s', name: 'Demo' }, run_id: 'r1',
      review: [{ case: 'c1', test: 'mod::t1', title: '', repo: '', category: null, failed_by: ['Alfa', 'Beta'] }] });
    expect(parseBenchCaseDetail({ id: 'c1', prompt: '# P', interface: null, hidden: [{ path: 't.ts', text: 'x', truncated: true }] }))
      .toEqual({ id: 'c1', prompt: '# P', interface: null, hidden: [{ path: 't.ts', text: 'x', truncated: true }] });
  });
});

describe('frase do veredito', () => {
  it('empate diz a qualidade e o que foi claro no custo e no tempo, sem nomear quem foi melhor', () => {
    const text = benchVerdictText(verdict('tie', 4), name);
    expect(text.win).toBe(false);
    expect(text.head).toBe([m.bench_mobile_verdict_tie(), m.bench_mobile_verdict_half({ nome: 'Beta' }), m.bench_mobile_verdict_sooner({ nome: 'Alfa' })].join(' '));
    expect(text.why).toEqual([
      m.bench_mobile_why_tie({ points: m.bench_mobile_points_many({ n: '4' }), tasks: m.bench_mobile_task_many({ n: '11' }) }),
      m.bench_mobile_why_ungraded({ nome: 'Alfa', tasks: m.bench_mobile_task_one() }),
    ]);
  });

  it('tempos quase iguais não dizem quem terminou antes', () => {
    expect(benchVerdictText(verdict('tie', 4, { time_a: 18, time_b: 19 }), name).head).not.toContain(m.bench_mobile_verdict_sooner({ nome: 'Alfa' }));
  });

  it('o custo é por tarefa: longe da metade sai em porcentagem', () => {
    const head = (extra: Partial<BenchVerdict>) => benchVerdictText(verdict('tie', 4, extra), name).head;
    expect(head({ cost_a: 10, cost_b: 2 })).toContain(m.bench_mobile_verdict_less({ nome: 'Beta', n: '80' }));
    // A soma maior com o dobro das tarefas é o mesmo preço.
    expect(head({ cost_a: 2, total_a: 24, cost_b: 1, total_b: 12, time_a: null })).toBe(m.bench_mobile_verdict_tie());
  });

  it('com uma tarefa comparada diz que é pouco, sem falar em diferença', () => {
    const text = benchVerdictText(verdict('tie', 5, { n_paired: 1, differ: 1, margin: 0, graded_a: 12 }), name);
    expect(text.why).toEqual([m.bench_mobile_why_few({ tasks: m.bench_mobile_task_one() })]);
  });

  it('os pontos concordam em número com o que está escrito', () => {
    const why = (diff: number) => benchVerdictText(verdict('tie', diff), name).why[0];
    const tasks = m.bench_mobile_task_many({ n: '11' });
    expect(why(1)).toBe(m.bench_mobile_why_tie({ points: m.bench_mobile_points_one(), tasks }));
    expect(why(-2.5)).toBe(m.bench_mobile_why_tie({ points: m.bench_mobile_points_many({ n: '2,5' }), tasks }));
  });

  it('vitória só com win do servidor, para a maior média', () => {
    const text = benchVerdictText(verdict('win', -12), name);
    expect(text.win).toBe(true);
    expect(text.head).toContain(m.bench_mobile_line_win({ nome: 'Beta' }));
    expect(benchVerdictText(verdict('tie', -30), name).win).toBe(false);
    // Vitória por diferença menor que meio décimo chega com diff 0: continua de quem está em a.
    const small = benchVerdictText(verdict('win', 0, { margin: 0 }), name);
    expect(small.win).toBe(true);
    expect(small.head).toContain(m.bench_mobile_line_win({ nome: 'Alfa' }));
  });

  it('com mais de dois agentes diz quais dois foram comparados', () => {
    const pair = m.bench_mobile_why_pair({ a: 'Alfa', b: 'Beta' });
    expect(benchVerdictText(verdict('exact', 0), name, 3).why[0]).toBe(pair);
    expect(benchVerdictText(verdict('exact', 0), name).why).not.toContain(pair);
  });

  it('a linha da lista resume o fim da comparação', () => {
    const run = (extra: object) => parseBenchOverview({ runs: [{ run_id: 'r', state: 'done', total: 4, done: 4,
      competitors: [{ id: 'a', name: 'Alfa', mean_pct: 70 }, { id: 'b', name: 'Beta' }], ...extra }] }).runs[0];
    const scores = m.bench_mobile_line_scores({ a: 'Alfa', b: 'Beta', nota_a: '80%', nota_b: '77,5%' });
    expect(benchRunLine(run({ verdict: verdict('tie', 2.5) }))).toEqual({ title: m.bench_mobile_line_tie(), detail: `${scores}. ${m.bench_mobile_verdict_half({ nome: 'Beta' })}` });
    expect(benchRunLine(run({ verdict: verdict('win', -12) }))?.title).toBe(m.bench_mobile_line_win({ nome: 'Beta' }));
    expect(benchRunLine(run({ verdict: null }))).toEqual({ title: m.bench_mobile_line_none(), detail: null });
    // Servidor antigo não manda o veredito no resumo: a linha não inventa "sem comparação".
    expect(benchRunLine(run({}))).toBeNull();
    expect(benchRunLine(run({ state: 'stopped', done: 1 }))).toEqual({ title: m.bench_mobile_stopped(), detail: m.bench_mobile_ready_one({ feitas: '1', total: '4' }) });
    expect(benchRunLine(run({ competitors: [{ id: 'a', name: 'Alfa', mean_pct: 70 }] }))).toEqual({ title: '70%', detail: m.bench_mobile_alone() });
    expect(benchRunLine(run({ competitors: [{ id: 'a', name: 'Alfa', mean_pct: null }] }))?.title).toBe(m.bench_mobile_no_grade());
    // Sem a nota no resumo (servidor antigo) não é o mesmo que sem nota.
    expect(benchRunLine(run({ competitors: [{ id: 'a', name: 'Alfa' }] }))).toBeNull();
  });

  it('o esforço desconhecido sai como veio, mesmo com nome de propriedade de objeto', () => {
    expect(benchEffort('high')).toBe(m.bench_mobile_effort({ nivel: m.reasoning_level_high().toLowerCase() }));
    expect(benchEffort('constructor')).toBe(m.bench_mobile_effort({ nivel: 'constructor' }));
  });

  it('a comparação de hoje sai pela hora e a de outro dia leva a data', () => {
    const at = new Date(2026, 4, 10, 9, 5);
    const ts = at.getTime() / 1000;
    expect(benchWhen(ts, new Date(2026, 4, 10, 20, 0))).toBe(m.bench_mobile_today({ hora: '09:05' }));
    expect(benchWhen(ts, new Date(2026, 4, 11, 0, 5))).toBe('10/05 09:05');
  });

  it('números no formato do idioma', () => {
    expect([benchPoints(93.8), benchPoints(100), benchPoints(99.96), benchUsd(0.5)]).toEqual(['93,8', '100', '100', 'US$ 0,50']);
    expect([benchElapsed(20), benchElapsed(125), benchElapsed(3900)]).toEqual(['menos de 1 min', '2 min', '1 h 05 min']);
    overwriteGetLocale(() => 'en');
    expect(benchPoints(93.8)).toBe('93.8');
  });
});

describe('placar e casos', () => {
  const exec = (kase: string, competitor: string, pct: number | null, cost: number) => ({
    exec_id: `${kase}-${competitor}`, case: kase, competitor, state: pct === null ? 'failed' : 'done', pct, ok: null, total: null, regressions: 0, cost_usd: cost, agent_s: 120,
  });
  const detail = () => parseBenchRunDetail({
    summary: { competitors: [{ id: 'a', name: 'Alfa' }, { id: 'b', name: 'Beta' }] },
    cases: [{ case: 'c1', category: 'front' }, { case: 'c2', category: 'back' }, { case: 'c3', category: 'back' }],
    execs: [exec('c1', 'a', 100, 1), exec('c1', 'b', 100, 2), exec('c2', 'a', null, 1), exec('c2', 'b', 50, 2), exec('c3', 'a', 90, 1), exec('c3', 'b', 60, 2)],
    report: { suspect_tests: [{ case: 'c3', tests: ['t::x'] }] },
  });

  it('um cartão por competidor com nota média, casos com nota e custo por caso', () => {
    const [a, b] = benchCompetitorCards(detail());
    expect([a.execs, a.graded, a.mean, a.cost, a.time]).toEqual([3, 2, 95, 1, 120]);
    expect([b.graded, b.mean, b.cost]).toEqual([3, 70, 2]);
  });

  it('as repetições de um caso contam juntas no cartão e na comparação', () => {
    const d = detail();
    d.execs = d.execs.filter((e) => e.case !== 'c1').concat([exec('c1', 'a', 100, 1), exec('c1', 'a', 0, 1), exec('c1', 'a', 0, 1),
      exec('c1', 'b', 100, 1), exec('c1', 'b', 100, 1), exec('c1', 'b', null, 1)] as typeof d.execs);
    const [a, b] = benchCompetitorCards(d);
    expect([a.execs, a.graded, a.cost]).toEqual([3, 2, 5 / 3]);
    expect(b.mean).toBe((50 + 60 + 100) / 3);
    const c1 = benchCaseGroups(d, ['a', 'b']).differ.find((r) => r.info.case === 'c1')!;
    expect([c1.cells[0]?.pct, c1.cells[0]?.cost_usd, c1.cells[1]?.pct]).toEqual([33.3, 3, 100]);
  });

  it('separa as diferentes das iguais; a que caiu para um só vem depois das que têm nota dos dois', () => {
    const groups = benchCaseGroups(detail(), ['a', 'b']);
    expect(groups.differ.map((r) => [r.info.case, r.suspect])).toEqual([['c3', true], ['c2', false]]);
    expect(groups.same.map((r) => r.info.case)).toEqual(['c1']);
    expect(groups.none).toEqual([]);
  });

  it('a tarefa que só um agente fez não entra na comparação', () => {
    const d = detail();
    d.execs = d.execs.filter((e) => !(e.case === 'c3' && e.competitor === 'b'));
    const groups = benchCaseGroups(d, ['a', 'b']);
    expect([groups.differ, groups.same, groups.none].map((rows) => rows.map((r) => r.info.case))).toEqual([['c2'], ['c1'], ['c3']]);
    expect(benchCaseGroups(d, ['a']).none).toHaveLength(3);
  });
});

describe('andamento', () => {
  const one = (kase: string, competitor: string, state: string, agent_s: number | null = null) => ({ exec_id: `${kase}-${competitor}`, case: kase, competitor, state, agent_s });
  const run = (extra: object = {}) => parseBenchOverview({ active: { run_id: 'r', state: 'running', total: 24, done: 12, failed: 1, created_ts: 1000,
    cost_usd: 17.78, estimate_usd: 30.5, running: [{ exec_id: 'x', case: 'x', competitor: 'a', since_ts: 4000 }], ...extra } }).active!;
  const execs = (...list: object[]) => parseBenchRunDetail({ summary: {}, execs: list }).execs;
  const paced = execs(one('c1', 'a', 'done', 200), one('c1', 'b', 'done', 300), one('c2', 'a', 'failed', 900));

  it('as sem nota já estão nas prontas, e o que falta sai do tempo das que terminaram', () => {
    // As da fila pela média das prontas, mais o que resta da que anda.
    expect(benchLiveText(run(), paced, 4050)).toEqual({
      done: 12, total: 24, progress: 0.5, ready: m.bench_mobile_ready_many({ feitas: '12', total: '24' }),
      left: m.bench_mobile_left({ tempo: benchElapsed(11 * 250 + 200) }), spent: m.bench_mobile_spent({ gasto: 'US$ 17,78', previsto: 'US$ 30,50' }),
      failed: m.bench_mobile_failed_one(),
    });
    expect(benchLiveText(run({ estimate_usd: null }), [], 1000).spent).toBe(m.bench_mobile_spent_only({ gasto: 'US$ 17,78' }));
    expect(benchLiveText(run({ estimate_usd: null, cost_partial: true }), [], 1000).spent)
      .toBe(m.bench_mobile_spent_only({ gasto: m.bench_mobile_cost_at_least({ valor: 'US$ 17,78' }) }));
  });

  it('o duelo andando conta páginas e não fala em gasto', () => {
    const live = benchLiveText(run({ kind: 'duel', cost_usd: 0, estimate_usd: null }), [], 1000);
    expect([live.ready, live.spent]).toEqual([benchDuelPagesReady(12, 24), '']);
  });

  it('o tempo que falta só aparece depois da primeira pronta e com a comparação andando', () => {
    expect([benchTimeLeft(run(), [], 4050), benchTimeLeft(run({ running: [] }), paced, 4050), benchTimeLeft(run({ state: 'stopping' }), paced, 4050)]).toEqual([null, null, null]);
  });

  it('o tempo parado não entra na conta, nem as tarefas de quem está pausado', () => {
    expect(benchTimeLeft(run({ created_ts: 1000 - 86400 }), paced, 4050)).toBe(11 * 250 + 200);
    const held = execs(one('c1', 'a', 'done', 100), one('c2', 'b', 'queue'), one('c3', 'b', 'queue'));
    expect(benchTimeLeft(run({ total: 6, done: 1, paused: [{ competitor: 'b' }] }), held, 4000)).toBe(300);
    // O total já veio sem as de quem saiu: elas não saem de novo.
    expect(benchTimeLeft(run({ total: 4, done: 1, dropped: ['b'] }), execs(one('c1', 'a', 'done', 100), one('c2', 'b', 'queue')), 4000)).toBe(300);
  });
});
