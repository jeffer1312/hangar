import { beforeEach, describe, expect, it } from 'vitest';
import { overwriteGetLocale } from './paraglide/runtime';
import {
  benchCaseRows, benchCompetitorCards, benchElapsed, benchLiveText, benchPoints, benchRunActive, benchUsd, benchVerdictLine, benchVerdictText,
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
    expect(overview.active!.competitors).toEqual([{ id: 'a', name: 'Alfa' }]);
    expect(overview.runs.map((r) => [r.run_id, r.state])).toEqual([['r1', 'unknown']]);
    expect(overview.suites).toEqual([]);
    expect(parseBenchOverview(null)).toEqual({ active: null, interrupted: null, runs: [], suites: [] });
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

describe('frase do veredito, a mesma do nativo', () => {
  it('empate nunca diz que são iguais nem nomeia vencedor', () => {
    const text = benchVerdictText(verdict('tie', 4), name);
    expect(text.head).toBe('Empate: não dá para dizer quem é melhor.');
    expect(text.pill).toBe('EMPATE');
    expect(text.win).toBe(false);
    const all = `${text.head} ${text.body} ${text.trust}`;
    expect(all).not.toContain('são iguais');
    expect(all).not.toContain('Vitória');
    expect(text.body).toContain('Beta custou metade');
    expect(text.body).toContain('Alfa terminou antes');
    expect(text.trust).toBe('Com margem de ±9 pontos, qualquer um dos dois pode ser o melhor. Só 2 casos tiveram nota diferente.');
    expect(text.chips.some((c) => c.warn && c.text.includes('Alfa: 1 caso sem nota'))).toBe(true);
  });

  it('tempos quase iguais não dizem quem terminou antes', () => {
    expect(benchVerdictText(verdict('tie', 4, { time_a: 18, time_b: 19 }), name).body).not.toContain('terminou antes');
  });

  it('empate com um caso comparado não fala em margem', () => {
    const text = benchVerdictText(verdict('tie', 5, { n_paired: 1, differ: 1, margin: 0 }), name);
    expect(text.trust).not.toContain('±');
    expect(text.chips.every((c) => !c.text.includes('±'))).toBe(true);
  });

  it('o chip da diferença concorda em número com os pontos', () => {
    const chip = (diff: number) => benchVerdictText(verdict('tie', diff), name).chips[0].text;
    expect([chip(0), chip(1), chip(-2.5)].map((t) => t.split(';')[0])).toEqual(['Diferença de 0 pontos', 'Diferença de 1 ponto', 'Diferença de 2,5 pontos']);
    overwriteGetLocale(() => 'en');
    expect([chip(0), chip(1), chip(1.5)].map((t) => t.split(';')[0])).toEqual(['0 points apart', '1 point apart', '1.5 points apart']);
  });

  it('empate exato é dito assim, no recorte', () => {
    const text = benchVerdictText(verdict('exact', 0, { differ: 0 }), name, 'front');
    expect(text.head).toBe('Empate exato.');
    expect(text.body).toContain('nos casos de front');
    expect(text.chips[0].text.startsWith('Diferença zero em 11 casos')).toBe(true);
  });

  it('vitória só com win do servidor, para a maior média', () => {
    const text = benchVerdictText(verdict('win', -12), name);
    expect([text.win, text.pill, text.head]).toEqual([true, 'VITÓRIA', 'Vitória do Beta.']);
    expect(benchVerdictText(verdict('tie', -30), name).win).toBe(false);
    // Vitória por diferença menor que meio décimo chega com diff 0: continua de quem está em a.
    const small = benchVerdictText(verdict('win', 0, { margin: 0 }), name);
    expect([small.win, small.head]).toEqual([true, 'Vitória do Alfa.']);
    expect(benchVerdictLine(verdict('win', 0), name).title).toBe('Vitória do Alfa');
  });

  it('sem comparação não há frase de notas', () => {
    const text = benchVerdictText({ ...verdict('none', 0), graded_a: 0, total_a: 0, graded_b: 0, total_b: 0 }, name, 'back');
    expect(text.head).toBe('Sem comparação ainda.');
    expect(text.chips).toEqual([]);
    expect(text.body).toContain('nos casos de back');
  });

  it('a linha da lista resume o veredito', () => {
    expect(benchVerdictLine(verdict('tie', 2.5), name)).toEqual({ title: 'Empate', detail: 'Alfa 80% × Beta 77,5%' });
    expect(benchVerdictLine(verdict('win', -12), name).title).toBe('Vitória do Beta');
    expect(benchVerdictLine(verdict('none', 0), name)).toEqual({ title: 'Sem comparação', detail: null });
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
    const c1 = benchCaseRows(d, ['a', 'b']).find((r) => r.info.case === 'c1')!;
    expect([c1.cells[0]?.pct, c1.cells[0]?.cost_usd, c1.cells[1]?.pct, c1.differs]).toEqual([100 / 3, 3, 100, true]);
  });

  it('os que diferem vêm primeiro, depois os sem nota, por fim os iguais', () => {
    const rows = benchCaseRows(detail(), ['a', 'b']);
    expect(rows.map((r) => [r.info.case, r.differs, r.suspect])).toEqual([['c3', true, true], ['c2', true, false], ['c1', false, false]]);
  });
});

it('o andamento conta prontas e caídas, o tempo e o gasto contra o previsto', () => {
  const run = parseBenchOverview({ active: { run_id: 'r', state: 'running', total: 24, done: 12, failed: 1, created_ts: 1000, cost_usd: 17.78, estimate_usd: 30.5 } }).active!;
  const live = benchLiveText(run, 1000 + 50 * 60);
  expect(live).toEqual({ finished: 13, total: 24, progress: 13 / 24, line: '13 de 24 · 50 min', spent: 'US$ 17,78 de US$ 30,50',
    failed: '1 execução caiu: a rodada segue, o caso fica sem nota' });
  expect(benchLiveText({ ...run, estimate_usd: null, failed: 0 }, 1000).spent).toBe('US$ 17,78 gastos');
});
