// @vitest-environment happy-dom
import { act, createElement, useEffect, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { benchMinutes, benchPct, benchUsd, configureApi, _limparEsfriamentoParaTestes, type Server } from '@hangar/core';
import { useServers } from '../../stores/servers';
import * as m from '@hangar/core/src/paraglide/messages';
import { clearBenchFeed, setBenchFeed, staleBenchFeed } from './benchFeed';
import { BenchRoute } from './BenchScreen';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const nav = vi.hoisted(() => ({ params: {} as Record<string, string>, push: vi.fn(), title: '' }));
vi.mock('expo-router', () => ({
  useLocalSearchParams: () => nav.params, useRouter: () => nav, useIsFocused: () => true,
  useFocusEffect: (effect: () => void) => useEffect(effect, [effect]),
  Stack: { Screen: ({ options }: { options: { title: string } }) => { nav.title = options.title; return null; } },
}));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 0 }));
vi.mock('expo-secure-store', () => ({ setItemAsync: vi.fn().mockResolvedValue(undefined), getItemAsync: vi.fn().mockResolvedValue(null) }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../../stores/sessions', () => ({ useSessions: { getState: () => ({ retain: () => () => {} }) } }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({ paragraph: {} }) }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown }: { markdown: string }) => createElement('article', null, markdown) }));

const server: Server = { id: 'casa', label: 'casa', baseUrl: 'http://casa:8765', token: 'token-casa' };
const NOW = 1_800_000_000;
const now = () => NOW;
const competitors = [{ id: 'a', name: 'Alfa' }, { id: 'b', name: 'Beta' }];
const activeRun = (done: number) => ({ run_id: 'r2', created_ts: now() - 50 * 60, suite_name: 'Loja de brinquedo', suite_path: '/suites/toy', state: 'running',
  total: 8, done, failed: 1, running: [], cost_usd: 3.5, estimate_usd: 9, competitors, cases: ['c1', 'c2', 'c3', 'c4'], env: 'clean', error: null });
const lastRun = { ...activeRun(8), run_id: 'r1', state: 'done', failed: 0, created_ts: now() - 86400 };
const verdict = { kind: 'tie', a: 'a', b: 'b', mean_a: 95.3, mean_b: 93.1, diff: 2.2, margin: 9, n_paired: 3, differ: 1, graded_a: 3, total_a: 3,
  graded_b: 3, total_b: 3, cost_a: 6, cost_b: 3, time_a: 300, time_b: 330 };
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
const calls = (path: string) => fetcher.mock.calls.filter((c) => String(c[0]).includes(path)).length;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(NOW * 1000);
  container = document.createElement('div'); root = createRoot(container);
  nav.params = {}; nav.push.mockClear();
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

it('mostra a rodada em andamento, a última rodada e os casos para revisar, sem começar rodada', async () => {
  await render();
  expect(nav.title).toBe(m.native_settings_page_bench());
  expect(text()).toContain(m.native_bench_run_now());
  expect(text()).toContain('Alfa × Beta');
  expect(text()).toContain(m.bench_mobile_progress({ feitas: '5', total: '8', tempo: m.native_bench_elapsed_min({ n: '50' }) }));
  expect(text()).toContain(m.bench_mobile_spent({ gasto: benchUsd(3.5), previsto: benchUsd(9) }));
  expect(text()).toContain(m.native_bench_live_failed_one());
  expect(text()).toContain(m.bench_mobile_line_tie());
  expect(text()).toContain(m.bench_mobile_line_scores({ a: 'Alfa', b: 'Beta', nota_a: benchPct(95.3), nota_b: benchPct(93.1) }));
  expect(text()).toContain(m.bench_mobile_desktop_only());
  expect(text()).not.toContain(m.native_bench_new_start());
  expect(container.querySelector('[aria-label="' + m.native_bench_cases_review_title() + '"]')?.textContent).toContain('1');
  await press(m.native_bench_cases_review_title());
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'review', suite: '/suites/toy' } });
});

it('o evento da bancada atualiza o andamento na hora e o fim relê a página', async () => {
  await render();
  const overviews = calls('/api/bench/overview');
  await act(async () => setBenchFeed('casa', { active: { ...activeRun(4), done: 6, total: 8, failed: 0, competitors, running: [], estimate_usd: 9, error: null, cases: 4,
    created_ts: now() - 50 * 60, run_id: 'r2', suite_name: 'Loja de brinquedo', suite_path: '/suites/toy', state: 'running', cost_usd: 4, env: 'clean' }, finished: null, available: true }));
  expect(text()).toContain(m.bench_mobile_progress({ feitas: '6', total: '8', tempo: m.native_bench_elapsed_min({ n: '50' }) }));
  routes['/api/bench/overview'] = json({ active: null, runs: [{ ...activeRun(8), state: 'done' }, lastRun], suites: [] });
  await act(async () => setBenchFeed('casa', { active: null, finished: { run_id: 'r2', state: 'done' }, available: true }));
  expect(calls('/api/bench/overview')).toBeGreaterThan(overviews);
  expect(text()).not.toContain(m.native_bench_run_now());
});

it('a releitura que falha mantém o que já aparece', async () => {
  await render();
  expect(text()).toContain(m.native_bench_run_now());
  routes['/api/bench/overview'] = json({ detail: 'x' }, 500);
  const overviews = calls('/api/bench/overview');
  await act(async () => setBenchFeed('casa', { active: null, finished: { run_id: 'r2', state: 'done' }, available: true }));
  expect(calls('/api/bench/overview')).toBeGreaterThan(overviews);
  expect(text()).toContain(m.bench_mobile_last_run());
  expect(text()).not.toContain(m.orq_panel_retry());
});

it('com o stream fora, o evento guardado não esconde a rodada que a leitura traz', async () => {
  await act(async () => setBenchFeed('casa', { active: null, finished: null, available: true }));
  await render();
  expect(text()).not.toContain(m.native_bench_run_now());
  await act(async () => staleBenchFeed('casa'));
  expect(text()).toContain(m.native_bench_run_now());
});

it('o stream que cai com a rodada andando relê o andamento', async () => {
  await render();
  await act(async () => setBenchFeed('casa', { active: { ...activeRun(4), done: 6, total: 8, failed: 0, competitors, running: [], estimate_usd: 9, error: null, cases: 4,
    created_ts: now() - 50 * 60, run_id: 'r2', suite_name: 'Loja de brinquedo', suite_path: '/suites/toy', state: 'running', cost_usd: 4, env: 'clean' }, finished: null, available: true }));
  const overviews = calls('/api/bench/overview');
  await act(async () => staleBenchFeed('casa'));
  expect(calls('/api/bench/overview')).toBeGreaterThan(overviews);
});

it('a rodada interrompida não aparece como andando: vai para a última rodada com o motivo e o aviso do desktop', async () => {
  const stuck = { ...activeRun(5), state: 'interrupted', error: 'teto de US$ 5.00 atingido (US$ 5.20 gastos até aqui)' };
  routes['/api/bench/overview'] = json({ active: null, interrupted: stuck, runs: [stuck, lastRun], suites: [] });
  routes['/api/bench/runs/r2'] = json({ ...runDetail, summary: stuck });
  await render();
  expect(text()).not.toContain(m.native_bench_run_now());
  expect(text()).toContain(m.native_bench_interrupted_title());
  expect(text()).toContain('teto de US$ 5.00 atingido');
  expect(text()).toContain(m.bench_mobile_continue_desktop());
  await press(m.native_bench_interrupted_title());
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'result', run: 'r2' } });
});

it('erro mostra o motivo e tenta de novo; servidor sem bancada pede atualização; sem rodada mostra o vazio', async () => {
  routes['/api/bench/overview'] = json({ detail: 'x' }, 404);
  await render();
  expect(text()).toContain(m.native_bench_old_server());
  routes['/api/bench/overview'] = json({ active: null, runs: [], suites: [] });
  await press(m.orq_panel_retry());
  expect(text()).toContain(m.native_bench_empty_title());
  expect(text()).toContain(m.bench_mobile_desktop_only());
});

it('rodada sem veredito na última rodada não repete o nome da suíte na descrição', async () => {
  routes['/api/bench/runs/r1'] = json({ ...runDetail, verdict: { all: null, front: null, back: null } });
  await render();
  const row = container.querySelector('[aria-label="Loja de brinquedo"]');
  expect(row?.textContent).toContain(m.bench_mobile_line_none());
  expect(row?.textContent?.split('Loja de brinquedo')).toHaveLength(2);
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

it('o resultado traz a frase, um cartão por competidor e só os casos que diferem; o resto abre num toque', async () => {
  nav.params = { view: 'result', run: 'r1' };
  await render();
  expect(nav.title).toBe(m.native_bench_tab_result());
  expect(text()).toContain(m.native_bench_pill_tie());
  expect(text()).toContain(m.native_bench_verdict_tie_head());
  expect(text()).not.toContain('são iguais');
  expect(text()).toContain(m.bench_mobile_cost_time({ custo: benchUsd(2), tempo: benchMinutes(300) }));
  expect(text()).toContain('Desconto no carrinho');
  expect(text()).not.toContain('Frete');
  await press(m.bench_mobile_same_many({ n: '2' }));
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
  expect(text()).toContain(`${m.native_bench_cases_missed({ quem: m.native_bench_cases_and({ a: 'Alfa', b: 'Beta' }) })} cupom::expira`);
  await press('c3 · Cupom');
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'case', suite: '/suites/toy', case: 'c3' } });
  await act(async () => root.unmount());
  root = createRoot(container);
  nav.params = { view: 'case', suite: '/suites/toy', case: 'c3' };
  await render();
  expect(container.querySelector('article')?.textContent).toBe('# Cupom que expira');
  expect(text()).toContain(m.native_bench_cases_hidden_file({ arquivo: 'tests/cupom.test.ts' }));
  expect(text()).toContain('expect(expired).toBe(true)');
  expect(text()).not.toContain('…');
  expect(String(fetcher.mock.calls.at(-1)![0])).toBe('http://casa:8765/api/bench/suites/case?suite=%2Fsuites%2Ftoy&case=c3');
});
