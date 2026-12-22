// @vitest-environment happy-dom
import { act, createElement, useEffect, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { benchElapsed, benchMinutes, benchPct, benchTasks, benchUsd, configureApi, _limparEsfriamentoParaTestes, type BenchRunSummary, type Server } from '@hangar/core';
import { useServers } from '../../stores/servers';
import * as m from '@hangar/core/src/paraglide/messages';
import { clearBenchFeed, setBenchFeed, staleBenchFeed } from './benchFeed';
import { resetKept } from '../config/keptState';
import { BenchRoute } from './BenchScreen';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const nav = vi.hoisted(() => ({ params: {} as Record<string, string>, push: vi.fn(), title: '' }));
const live = vi.hoisted(() => ({ byServerRecord: {} as Record<string, object[]>, retain: () => () => {} }));
vi.mock('expo-router', () => ({
  useLocalSearchParams: () => nav.params, useRouter: () => nav,
  useFocusEffect: (effect: () => void) => useEffect(effect, [effect]),
  Stack: { Screen: ({ options }: { options: { title: string } }) => { nav.title = options.title; return null; } },
}));
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true, useHeaderHeight: () => 0 }));
vi.mock('expo-secure-store', () => ({ setItemAsync: vi.fn().mockResolvedValue(undefined), getItemAsync: vi.fn().mockResolvedValue(null) }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../../stores/sessions', () => ({ useSessions: Object.assign((pick: (s: typeof live) => unknown) => pick(live), { getState: () => live }) }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: ReactNode }) => createElement('section', null, children) }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({ paragraph: {} }) }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown }: { markdown: string }) => createElement('article', null, markdown) }));

const server: Server = { id: 'casa', label: 'casa', baseUrl: 'http://casa:8765', token: 'token-casa' };
const NOW = 1_800_000_000;
const now = () => NOW;
const competitors = [{ id: 'a', name: 'Alfa' }, { id: 'b', name: 'Beta' }];
const activeRun = (done: number) => ({ run_id: 'r2', created_ts: now() - 50 * 60, suite_name: 'Loja de brinquedo', suite_path: '/suites/toy', state: 'running',
  total: 8, done, failed: 1, running: [], cost_usd: 3.5, estimate_usd: 9, competitors, cases: ['c1', 'c2', 'c3', 'c4'], env: 'clean', error: null });
const verdict = { kind: 'tie', a: 'a', b: 'b', mean_a: 95.3, mean_b: 93.1, diff: 2.2, margin: 9, n_paired: 3, differ: 1, graded_a: 3, total_a: 3,
  graded_b: 3, total_b: 3, cost_a: 6, cost_b: 3, time_a: 300, time_b: 330 };
const lastRun = { ...activeRun(8), run_id: 'r1', state: 'done', failed: 0, created_ts: now() - 86400, verdict };
/** A comparação ativa como o evento da lista a entrega. */
const eventRun = (done: number): BenchRunSummary => ({ ...activeRun(done), state: 'running', failed: 0, cases: 4, cost_usd: 4, paused: [], dropped: [], capped: false,
  competitors: competitors.map((x) => ({ ...x, harness: null, effort: null, mean_pct: null })) });
const exec = (kase: string, competitor: string, pct: number | null) => ({ exec_id: `${kase}-${competitor}`, case: kase, competitor,
  state: pct === null ? 'failed' : 'done', pct, cost_usd: competitor === 'a' ? 2 : 1, agent_s: 300 });
const runDetail = { summary: lastRun, verdict: { all: verdict, front: null, back: null },
  execs: [exec('c1', 'a', 100), exec('c1', 'b', 50), exec('c2', 'a', 80), exec('c2', 'b', 80), exec('c3', 'a', 70), exec('c3', 'b', 70)],
  cases: [{ case: 'c1', title: 'Desconto no carrinho', category: 'front' }, { case: 'c2', title: 'Frete', category: 'back' }, { case: 'c3', title: 'Cupom', category: 'back' }],
  report: { suspect_tests: [] }, holdout: null };
const suiteCases = { suite: { path: '/suites/toy', name: 'Loja de brinquedo' }, run: { run_id: 'r1' },
  review: [{ case: 'c3', test: 'cupom::expira', title: 'Cupom', failed_by: ['Alfa', 'Beta'] }] };

let container: HTMLDivElement;
let root: Root;
let routes: Record<string, () => Response>;
let fetcher: ReturnType<typeof vi.fn>;
const json = (data: unknown, status = 200) => () => new Response(JSON.stringify(data), { status });
const render = () => act(async () => root.render(createElement(BenchRoute)));
const text = () => container.textContent ?? '';
const press = (label: string) => act(async () => {
  const button = [...container.querySelectorAll<HTMLElement>('button, [role="button"]')].find((b) => b.getAttribute('aria-label') === label);
  expect(button, label).toBeTruthy();
  button!.click();
});
const row = () => container.querySelector('button[aria-label="Alfa × Beta"]');
const posts = (path: string) => fetcher.mock.calls.filter((c) => new URL(String(c[0])).pathname === path && (c[1] as RequestInit)?.method === 'POST').length;
const calls = (path: string) => fetcher.mock.calls.filter((c) => String(c[0]).includes(path)).length;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(NOW * 1000);
  container = document.createElement('div'); root = createRoot(container);
  nav.params = {}; nav.push.mockClear();
  live.byServerRecord = {};
  resetKept();
  _limparEsfriamentoParaTestes();
  clearBenchFeed();
  useServers.setState({ ready: true, activeId: 'casa', servers: [server] });
  configureApi({ getBaseUrl: () => server.baseUrl, getToken: () => server.token, onUnauthorized: vi.fn(), origin: null, createEventSource: vi.fn() });
  routes = {
    '/api/bench/overview': json({ active: activeRun(4), runs: [activeRun(4), lastRun], suites: [{ path: '/suites/toy', name: 'Loja de brinquedo', cases: 4, front: 1, back: 3 }] }),
    '/api/bench/runs/r1': json(runDetail),
    '/api/bench/suites/cases': json(suiteCases),
    '/api/bench/suites/case': json({ id: 'c3', prompt: '# Cupom que expira', interface: null, hidden: [{ path: 'tests/cupom.test.ts', text: 'expect(expired).toBe(true)', truncated: false }] }),
  };
  fetcher = vi.fn(async (url: string) => {
    const path = new URL(url).pathname;
    const route = routes[path];
    return route ? route() : new Response('{}', { status: 404 });
  });
  vi.stubGlobal('fetch', fetcher);
});
afterEach(async () => { await act(async () => root.unmount()); clearBenchFeed(); vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers(); });

it('mostra a comparação em andamento, as já feitas e as tarefas para revisar, sem começar outra', async () => {
  const busy = { ...activeRun(4), running: [{ exec_id: 'c3-a', case: 'c3', competitor: 'a', since_ts: now() }] };
  routes['/api/bench/overview'] = json({ active: busy, runs: [busy, lastRun], suites: [{ path: '/suites/toy', name: 'Loja de brinquedo', cases: 4, front: 1, back: 3 }] });
  routes['/api/bench/runs/r2'] = json({ ...runDetail, summary: busy, execs: [exec('c1', 'a', 100), exec('c1', 'b', 50)] });
  await render();
  expect(nav.title).toBe(m.native_settings_page_bench());
  expect(text()).toContain(m.bench_mobile_now());
  expect(text()).toContain('Alfa × Beta');
  expect(text()).toContain(m.bench_mobile_ready_many({ feitas: '4', total: '8' }));
  expect(text()).toContain(m.bench_mobile_left({ tempo: benchElapsed(4 * 300) }));
  expect(text()).toContain(m.bench_mobile_spent({ gasto: benchUsd(3.5), previsto: benchUsd(9) }));
  expect(text()).toContain(m.bench_mobile_failed_one());
  expect(row()?.textContent).toContain(m.bench_mobile_line_tie());
  expect(row()?.textContent).toContain(m.bench_mobile_line_scores({ a: 'Alfa', b: 'Beta', nota_a: benchPct(95.3), nota_b: benchPct(93.1) }));
  expect(text()).toContain(m.bench_mobile_desktop_only());
  expect(container.querySelector('[aria-label="' + m.bench_mobile_review_title() + '"]')?.textContent).toContain('1');
  await press(m.bench_mobile_review_title());
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'review', suite: '/suites/toy' } });
});

it('antes da primeira pronta não diz quanto falta', async () => {
  routes['/api/bench/overview'] = json({ active: { ...activeRun(0), failed: 0 }, runs: [], suites: [] });
  await render();
  expect(text()).toContain(m.bench_mobile_ready_many({ feitas: '0', total: '8' }));
  expect(text()).not.toContain(m.bench_mobile_left({ tempo: '|' }).split('|')[1]);
});

const confirmStop = () => act(async () => container.querySelector<HTMLElement>(`section button[aria-label="${m.bench_mobile_stop()}"]`)!.click());

it('parar pede confirmação, e só confirmado chega ao servidor', async () => {
  routes['/api/bench/runs/r2/stop'] = json({ run_id: 'r2' }, 202);
  await render();
  await press(m.bench_mobile_stop());
  expect(text()).toContain(m.bench_mobile_stop_title());
  await press(m.comum_cancelar());
  expect(text()).not.toContain(m.bench_mobile_stop_title());
  expect(posts('/api/bench/runs/r2/stop')).toBe(0);
  await press(m.bench_mobile_stop());
  routes['/api/bench/overview'] = json({ active: { ...activeRun(4), state: 'stopping' }, runs: [lastRun], suites: [] });
  await confirmStop();
  expect(posts('/api/bench/runs/r2/stop')).toBe(1);
  expect(container.querySelector(`button[aria-label="${m.bench_mobile_stopping()}"]`)).toBeTruthy();
  expect(container.querySelector(`button[aria-label="${m.bench_mobile_stop()}"]`)).toBeNull();
});

it('o parar recusado mostra o motivo e deixa tentar de novo', async () => {
  routes['/api/bench/runs/r2/stop'] = json({ detail: { code: 'bench_any', msg: 'disco cheio', params: {} } }, 409);
  await render();
  await press(m.bench_mobile_stop());
  await confirmStop();
  expect(text()).toContain('disco cheio');
  routes['/api/bench/runs/r2/stop'] = json({ detail: { code: 'bench_run_not_active', msg: 'x', params: {} } }, 409);
  await press(m.bench_mobile_stop());
  await confirmStop();
  expect(text()).toContain(m.bench_mobile_stop_ended());
});

it('o agente pausado mostra o motivo e deixa tentar de novo ou seguir sem ele', async () => {
  const paused = { ...activeRun(4), paused: [{ competitor: 'b', reason: 'a conta saiu', since_ts: now() - 60 }] };
  routes['/api/bench/overview'] = json({ active: paused, runs: [], suites: [] });
  routes['/api/bench/runs/r2/competitors/b/retry'] = json({ detail: { code: 'bench_any', msg: 'ainda sem conta', params: {} } }, 409);
  routes['/api/bench/runs/r2/competitors/b/drop'] = json({ run_id: 'r2' }, 202);
  await render();
  expect(text()).toContain(m.bench_mobile_paused_title({ nome: 'Beta' }));
  expect(text()).toContain('a conta saiu');
  await press(m.bench_mobile_retry());
  expect(posts('/api/bench/runs/r2/competitors/b/retry')).toBe(1);
  expect(text()).toContain('ainda sem conta');
  routes['/api/bench/overview'] = json({ active: { ...activeRun(4), total: 5, dropped: ['b'] }, runs: [], suites: [] });
  await press(m.bench_mobile_drop());
  expect(posts('/api/bench/runs/r2/competitors/b/drop')).toBe(1);
  expect(text()).not.toContain(m.bench_mobile_paused_title({ nome: 'Beta' }));
  expect(text()).toContain(m.bench_mobile_agent_dropped());
});

it('a interrompida que só espera o agente pausado se resolve aqui, sem mandar para o computador', async () => {
  const stuck = { ...activeRun(5), state: 'interrupted', paused: [{ competitor: 'b', reason: 'a conta saiu' }] };
  routes['/api/bench/overview'] = json({ active: null, interrupted: stuck, runs: [stuck], suites: [] });
  await render();
  expect(container.querySelector(`button[aria-label="${m.bench_mobile_retry()}"]`)).toBeTruthy();
  expect(text()).not.toContain(m.bench_mobile_continue_desktop());
});

it('parada pelo teto manda continuar pelo computador, e quem ficou sozinho não tem com quem seguir', async () => {
  const stuck = { ...activeRun(5), state: 'interrupted', capped: true, error: 'gastou o teto', dropped: ['a'], paused: [{ competitor: 'b', reason: 'a conta saiu' }] };
  routes['/api/bench/overview'] = json({ active: null, interrupted: stuck, runs: [stuck], suites: [] });
  await render();
  expect(text()).toContain('gastou o teto');
  expect(text()).toContain(m.bench_mobile_continue_desktop());
  for (const label of [m.bench_mobile_retry(), m.bench_mobile_drop()]) expect(container.querySelector(`button[aria-label="${label}"]`)).toBeNull();
});

it('cada agente mostra a tarefa pelo título, a última mensagem da sessão e abre a conversa', async () => {
  live.byServerRecord = { casa: [{ serverId: 'casa', name: 'bench c2', state: 'idle', bench_env: 'clean', last_reply: 'Achei o cálculo do frete.', jsonl: null }] };
  routes['/api/bench/overview'] = json({ active: { ...activeRun(4), running: [{ exec_id: 'e1', case: 'c2', competitor: 'a', since_ts: now() - 180, session: 'bench c2' }] }, runs: [], suites: [] });
  routes['/api/bench/runs/r2'] = json({ ...runDetail, summary: activeRun(4) });
  await render();
  expect(text()).toContain('Frete');
  expect(text()).toContain(m.bench_mobile_since({ tempo: benchElapsed(180) }));
  expect(text()).toContain('Achei o cálculo do frete.');
  expect(text()).toContain(m.bench_mobile_agent_idle());
  await press(`${m.bench_mobile_open_chat()}: Alfa, Frete`);
  expect(nav.push).toHaveBeenCalledWith('/s/casa/bench%20c2');
});

it('o evento da bancada atualiza o andamento na hora e o fim relê a página', async () => {
  await render();
  const overviews = calls('/api/bench/overview');
  await act(async () => setBenchFeed('casa', { active: eventRun(6), finished: null, available: true }));
  expect(text()).toContain(m.bench_mobile_ready_many({ feitas: '6', total: '8' }));
  routes['/api/bench/overview'] = json({ active: null, runs: [{ ...activeRun(8), state: 'done' }, lastRun], suites: [] });
  await act(async () => setBenchFeed('casa', { active: null, finished: { run_id: 'r2', state: 'done' }, available: true }));
  expect(calls('/api/bench/overview')).toBeGreaterThan(overviews);
  expect(text()).not.toContain(m.bench_mobile_now());
});

it('a releitura que falha mantém o que já aparece', async () => {
  await render();
  expect(text()).toContain(m.bench_mobile_now());
  routes['/api/bench/overview'] = json({ detail: 'x' }, 500);
  const overviews = calls('/api/bench/overview');
  await act(async () => setBenchFeed('casa', { active: null, finished: { run_id: 'r2', state: 'done' }, available: true }));
  expect(calls('/api/bench/overview')).toBeGreaterThan(overviews);
  expect(text()).toContain(m.bench_mobile_runs());
  expect(text()).not.toContain(m.orq_panel_retry());
});

it('com o stream fora, o evento guardado não esconde a comparação que a leitura traz', async () => {
  await act(async () => setBenchFeed('casa', { active: null, finished: null, available: true }));
  await render();
  expect(text()).not.toContain(m.bench_mobile_now());
  await act(async () => staleBenchFeed('casa'));
  expect(text()).toContain(m.bench_mobile_now());
});

it('o stream que cai com a rodada andando relê o andamento', async () => {
  await render();
  await act(async () => setBenchFeed('casa', { active: eventRun(6), finished: null, available: true }));
  const overviews = calls('/api/bench/overview');
  await act(async () => staleBenchFeed('casa'));
  expect(calls('/api/bench/overview')).toBeGreaterThan(overviews);
});

it('a comparação interrompida não aparece como andando: vai uma vez só para a lista, com o motivo e o aviso do computador', async () => {
  const stuck = { ...activeRun(5), state: 'interrupted', error: 'teto de US$ 5.00 atingido (US$ 5.20 gastos até aqui)' };
  routes['/api/bench/overview'] = json({ active: null, interrupted: stuck, runs: [stuck, lastRun], suites: [] });
  await render();
  expect(text()).not.toContain(m.bench_mobile_now());
  expect(text()).toContain(m.bench_mobile_interrupted());
  expect(text().split('teto de US$ 5.00 atingido')).toHaveLength(2);
  expect(text()).toContain(m.bench_mobile_continue_desktop());
  await press('Alfa × Beta');
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'result', run: 'r2' } });
});

it('erro mostra o motivo e tenta de novo; servidor sem bancada pede atualização; sem rodada mostra o vazio', async () => {
  routes['/api/bench/overview'] = json({ detail: 'x' }, 404);
  await render();
  expect(text()).toContain(m.native_bench_old_server());
  routes['/api/bench/overview'] = json({ active: null, runs: [], suites: [] });
  await press(m.orq_panel_retry());
  expect(text()).toContain(m.bench_mobile_empty_title());
  expect(text()).toContain(m.bench_mobile_desktop_only());
});

it('comparação sem base diz isso na linha; servidor que não manda o veredito no resumo não vira "sem comparação"', async () => {
  routes['/api/bench/overview'] = json({ active: null, runs: [{ ...lastRun, verdict: null }], suites: [] });
  await render();
  expect(row()?.textContent).toContain(m.bench_mobile_line_none());
  const { verdict: _none, ...old } = lastRun;
  routes['/api/bench/overview'] = json({ active: null, runs: [old], suites: [] });
  await act(async () => root.unmount());
  root = createRoot(container);
  await render();
  expect(row()?.textContent).not.toContain(m.bench_mobile_line_none());
});

it('o aviso de servidor antigo é só da página inicial: rodada que não existe mostra o erro dela', async () => {
  nav.params = { view: 'result', run: 'nada' };
  await render();
  expect(text()).not.toContain(m.native_bench_old_server());
  expect(text()).toContain(m.orq_panel_retry());
});

it('outra rodada na mesma tela mostra carregando, não o resultado da anterior', async () => {
  nav.params = { view: 'result', run: 'r1' };
  await render();
  expect(text()).toContain('Desconto no carrinho');
  let release: (response: Response) => void = () => {};
  routes['/api/bench/runs/r2'] = () => new Promise<Response>((resolve) => { release = resolve; }) as unknown as Response;
  nav.params = { view: 'result', run: 'r2' };
  await render();
  expect(text()).not.toContain('Desconto no carrinho');
  expect(text()).toContain(m.comum_carregando());
  await act(async () => release(json({ ...runDetail, cases: [{ case: 'c1', title: 'Outro caso', category: 'front' }] })()));
  expect(text()).toContain('Outro caso');
});

it('o resultado traz a frase, um cartão por agente e só as tarefas diferentes; as iguais abrem num toque', async () => {
  nav.params = { view: 'result', run: 'r1' };
  await render();
  expect(nav.title).toBe(m.bench_mobile_result());
  expect(text()).toContain(`${m.bench_mobile_verdict_tie()} ${m.bench_mobile_verdict_half({ nome: 'Beta' })}`);
  expect(text()).toContain(benchPct(250 / 3));
  expect(text()).toContain(m.bench_mobile_cost() + benchUsd(2));
  expect(text()).toContain(m.bench_mobile_time() + benchMinutes(300));
  expect(text()).toContain('Desconto no carrinho');
  expect(text()).toContain(`c1 · ${m.bench_mobile_front()}`);
  expect(text()).not.toContain('Frete');
  await press(m.bench_mobile_same({ tasks: benchTasks(2) }));
  expect(text()).toContain('Frete');
});

it('agente sozinho não fala em empate e lista as tarefas dele', async () => {
  routes['/api/bench/runs/r1'] = json({ ...runDetail, summary: { ...lastRun, competitors: [competitors[0]] }, verdict: { all: null, front: null, back: null },
    execs: runDetail.execs.filter((e) => e.competitor === 'a') });
  nav.params = { view: 'result', run: 'r1' };
  await render();
  expect(text()).toContain(`Alfa ${m.bench_mobile_alone()}`);
  expect(text()).not.toContain(m.bench_mobile_differ());
  expect(text()).toContain('Frete');
});

it('o teste escondido cortado pelo servidor diz que continua', async () => {
  routes['/api/bench/suites/case'] = json({ id: 'c3', prompt: '# P', interface: null, hidden: [{ path: 't.ts', text: 'parte', truncated: true }] });
  nav.params = { view: 'case', suite: '/suites/toy', case: 'c3' };
  await render();
  expect(text()).toContain('parte\n…');
});

it('a revisão abre o caso com o pedido e o teste escondido', async () => {
  nav.params = { view: 'review', suite: '/suites/toy' };
  await render();
  expect(text()).toContain(`${m.bench_mobile_missed({ quem: m.bench_mobile_and({ a: 'Alfa', b: 'Beta' }) })} cupom::expira`);
  await press('Cupom');
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'case', suite: '/suites/toy', case: 'c3' } });
  await act(async () => root.unmount());
  root = createRoot(container);
  nav.params = { view: 'case', suite: '/suites/toy', case: 'c3' };
  await render();
  expect(container.querySelector('article')?.textContent).toBe('# Cupom que expira');
  expect(text()).toContain(m.bench_mobile_hidden_file({ arquivo: 'tests/cupom.test.ts' }));
  expect(text()).toContain('expect(expired).toBe(true)');
  expect(text()).not.toContain('…');
  expect(String(fetcher.mock.calls.at(-1)![0])).toBe('http://casa:8765/api/bench/suites/case?suite=%2Fsuites%2Ftoy&case=c3');
});
