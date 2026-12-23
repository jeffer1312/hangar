// @vitest-environment happy-dom
import { act, createElement, useEffect, type ReactNode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import {
  benchDuelPagesReady, benchElapsed, benchPct, configureApi, duelCount, duelFailureLine, duelScore, _limparEsfriamentoParaTestes, type BenchEvent, type Server,
} from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useServers } from '../../stores/servers';
import { resetKept } from '../config/keptState';
import { useAnchors } from '../tour/anchors';
import { clearBenchFeed, setBenchFeed } from './benchFeed';
import { BenchRoute } from './BenchScreen';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
type WebProps = { source: { html: string } } & Record<string, unknown>;
const nav = vi.hoisted(() => ({ params: {} as Record<string, string>, push: vi.fn(), title: '' }));
const live = vi.hoisted(() => ({ byServerRecord: {} as Record<string, object[]>, retain: () => () => {} }));
const motion = vi.hoisted(() => ({ reduced: true }));
const web = vi.hoisted(() => ({ props: [] as Record<string, unknown>[] }));
vi.mock('expo-router', () => ({
  useLocalSearchParams: () => nav.params, useRouter: () => nav, useIsFocused: () => true,
  useFocusEffect: (effect: () => void) => useEffect(effect, [effect]),
  Stack: { Screen: ({ options }: { options: { title: string } }) => { nav.title = options.title; return null; } },
}));
vi.mock('expo-router/react-navigation', () => ({ useHeaderHeight: () => 0 }));
vi.mock('expo-secure-store', () => ({ setItemAsync: vi.fn().mockResolvedValue(undefined), getItemAsync: vi.fn().mockResolvedValue(null) }));
vi.mock('../../ui/Screen', () => ({ Screen: ({ children }: { children: ReactNode }) => createElement('main', null, children) }));
vi.mock('../../stores/sessions', () => ({ useSessions: Object.assign((pick: (s: typeof live) => unknown) => pick(live), { getState: () => live }) }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: ReactNode }) => createElement('section', null, children) }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({ paragraph: {} }) }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown }: { markdown: string }) => createElement('article', null, markdown) }));
vi.mock('react-native-reanimated', async (original) => ({ ...(await original<object>()), useReducedMotion: () => motion.reduced }));
vi.mock('react-native-webview', () => ({
  WebView: (props: WebProps) => { web.props.push(props); return createElement('div', { 'data-html': props.source.html }); },
}));

const server: Server = { id: 'casa', label: 'casa', baseUrl: 'http://casa:8765', token: 'token-casa' };
const NOW = 1_800_000_000;
const DUEL = '/api/bench/duels/r9';
const PAIRS = [['m1', 'p1', 'p2'], ['m2', 'p3', 'p1'], ['m3', 'p2', 'p3']];
const card = (id: string, name: string, position: number, wins: number, losses: number, extra: object = {}) => ({
  competitor: { id, name, harness: 'codex', engine: null, model: id, effort: null }, position, wins, ties: 0, losses, points: wins,
  agent_s: 240, usd: 0.5, usd_partial: false, pages: [], failed: [], thumb: null, ...extra,
});
const results = [card('a', 'Alfa', 1, 2, 0, { thumb: 'p1' }), card('b', 'Beta', 2, 1, 1), card('c', 'Gama', 3, 0, 2),
  card('d', 'Delta', 4, 0, 0, { agent_s: 0, usd: null, failed: [{ ask: 'duel-sales', reason: 'page_missing' }] })];

// O servidor de mentira guarda os votos; os nomes vão em toda resposta para a tela provar que só os mostra revelados.
let votes: Record<string, string>;
let revision: number;
let revealed: boolean;
let again: boolean;
let sent: { method: string; path: string; body: unknown }[];
let override: Record<string, () => Response>;
let container: HTMLDivElement;
let root: Root;
const json = (data: unknown, status = 200) => () => new Response(JSON.stringify(data), { status });
const refusal = (code: string, status: number, params: object = {}, msg = 'x') => json({ detail: { code, msg, params } }, status);
const duel = () => {
  const voted = Object.keys(votes).length;
  return { run_id: 'r9', phase: 'done', stage: revealed ? 'revealed' : voted < PAIRS.length ? 'voting' : 'counted', revision, again, voted, total: PAIRS.length,
    asks: [{ id: 'duel-sales', title: 'Painel', prompt: 'Faça um painel.', pages: ['p1', 'p2', 'p3'], failed: 1 }],
    matches: PAIRS.map(([id, a, b]) => ({ id, ask: 'duel-sales', a, b, vote: votes[id] ?? null })), last_vote: Object.keys(votes).at(-1) ?? null, results };
};
function respond(method: string, path: string, body: { choice?: string } | null): Response {
  const own = override[`${method} ${path}`];
  if (own) return own();
  const page = path.startsWith(`${DUEL}/pages/`) ? path.slice(`${DUEL}/pages/`.length) : '';
  if (page) return new Response(`<html><head></head><body>página ${page}</body></html>`);
  const match = path.startsWith(`${DUEL}/votes/`) ? path.slice(`${DUEL}/votes/`.length) : '';
  if (match && method === 'PUT') { votes[match] = body!.choice!; revision += 1; }
  if (match && method === 'DELETE') { delete votes[match]; revision += 1; }
  if (path === `${DUEL}/reveal`) { revealed = true; revision += 1; }
  if (path === `${DUEL}/restart`) { votes = {}; revealed = false; again = true; revision += 1; }
  return path.startsWith(DUEL) ? json(duel())() : new Response('{}', { status: 404 });
}

const text = () => container.textContent ?? '';
const render = () => act(async () => root.render(createElement(BenchRoute)));
const until = (check: () => void) => vi.waitFor(async () => { await act(async () => {}); check(); }, { timeout: 5000 });
const button = (label: string) => [...container.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label') === label);
const press = async (label: string) => {
  await until(() => expect(button(label)?.disabled, label).toBe(false));
  await act(async () => button(label)!.click());
};
const pages = () => [...container.querySelectorAll('[data-html]')].map((x) => /página (\w+)/.exec(x.getAttribute('data-html') ?? '')?.[1]);
const number = (n: number) => m.native_bench_duel_place({ n: String(n), total: '3' });
const calls = (method: string, path: string) => sent.filter((x) => x.method === method && x.path === path);
const feed = (extra: Partial<BenchEvent> = {}) => act(async () => setBenchFeed('casa', { active: null, finished: null, available: true, ...extra }));
const openDuel = async () => { nav.params = { view: 'duel', run: 'r9' }; await render(); };

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(NOW * 1000);
  container = document.createElement('div'); root = createRoot(container);
  nav.params = {}; nav.push.mockClear();
  live.byServerRecord = {}; motion.reduced = true; web.props = [];
  votes = {}; revision = 1; revealed = false; again = false; sent = []; override = {};
  resetKept();
  _limparEsfriamentoParaTestes();
  clearBenchFeed();
  useServers.setState({ ready: true, activeId: 'casa', servers: [server] });
  configureApi({ getBaseUrl: () => server.baseUrl, getToken: () => server.token, onUnauthorized: vi.fn(), origin: null, createEventSource: vi.fn() });
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    const { pathname: path } = new URL(String(url));
    const method = init?.method ?? 'GET';
    const body = typeof init?.body === 'string' ? JSON.parse(init.body) as { choice?: string } : null;
    sent.push({ method, path, body });
    return respond(method, path, body);
  }));
});
afterEach(async () => { await act(async () => root.unmount()); clearBenchFeed(); vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers(); });

it('mostra uma página por vez, isolada e sem o token, e nenhum nome antes de revelar', async () => {
  await openDuel();
  await until(() => expect(pages()).toEqual(['p1']));
  expect(nav.title).toBe(m.native_bench_tab_duel());
  expect(text()).toContain(number(1));
  expect(text()).toContain(m.native_bench_duel_failed_one({ count: '1' }));
  expect(text()).not.toContain(m.native_bench_duel_seen());
  await press(m.bench_mobile_duel_page({ letra: 'B' }));
  await until(() => expect(pages()).toEqual(['p2']));
  for (const name of ['Alfa', 'Beta', 'Gama', 'Delta']) expect(text()).not.toContain(name);
  expect(web.props.length).toBeGreaterThan(0);
  for (const props of web.props) {
    expect(JSON.stringify(props)).not.toContain(server.token);
    expect(Object.keys(props.source as object)).toEqual(['html']);
    for (const door of ['onMessage', 'injectedJavaScript', 'injectedJavaScriptBeforeContentLoaded', 'injectedJavaScriptObject']) expect(props[door], door).toBeUndefined();
    const allow = props.onShouldStartLoadWithRequest as (r: object) => boolean;
    expect(['about:blank', 'about:blank#precos', 'https://exemplo.com/', 'file:///x'].map((url) => allow({ url }))).toEqual([true, true, false, false]);
  }
});

it('votar leva ao próximo, e voltar um voto devolve o anterior', async () => {
  await openDuel();
  await press(m.native_bench_duel_a_wins());
  await until(() => expect(text()).toContain(number(2)));
  expect(calls('PUT', `${DUEL}/votes/m1`).map((x) => x.body)).toEqual([{ choice: 'a' }]);
  // A página à vista volta para a A do duelo novo.
  await until(() => expect(pages()).toEqual(['p3']));
  await press(m.bench_mobile_duel_undo());
  await until(() => expect(text()).toContain(number(1)));
  expect(calls('DELETE', `${DUEL}/votes/m1`)).toHaveLength(1);
  expect(button(m.bench_mobile_duel_undo())).toBeUndefined();
  // A página que volta a aparecer no mesmo pedido não é baixada de novo.
  await until(() => expect(pages()).toEqual(['p1']));
  expect(['p1', 'p2', 'p3'].map((page) => calls('GET', `${DUEL}/pages/${page}`).length)).toEqual([1, 1, 1]);
});

it('o aviso do próprio voto não relê o duelo que a resposta já trouxe', async () => {
  await openDuel();
  await press(m.native_bench_duel_a_wins());
  await until(() => expect(text()).toContain(number(2)));
  await feed({ duel: { run_id: 'r9', revision } });
  expect(calls('GET', DUEL)).toHaveLength(1);
  votes = { m1: 'a', m2: 'b' }; revision += 1;
  await feed({ duel: { run_id: 'r9', revision } });
  await until(() => expect(text()).toContain(number(3)));
  expect(calls('GET', DUEL)).toHaveLength(2);
});

it('a segunda votação avisa que os nomes já apareceram, também em quem não os viu aqui', async () => {
  again = true;
  await openDuel();
  await until(() => expect(text()).toContain(m.native_bench_duel_seen()));
});

it('a escolha fica marcada por um instante antes do próximo, e não aceita outro toque', async () => {
  motion.reduced = false;
  vi.useFakeTimers({ toFake: ['Date', 'setTimeout', 'clearTimeout'] });
  await openDuel();
  await press(m.native_bench_duel_b_wins());
  // Já respondeu, e o duelo votado continua à vista.
  await until(() => expect(button(m.native_bench_duel_b_wins())?.getAttribute('aria-busy')).toBe('false'));
  expect(votes).toEqual({ m1: 'b' });
  expect(text()).toContain(number(1));
  expect(button(m.native_bench_duel_a_wins())?.disabled).toBe(true);
  await act(async () => { vi.runOnlyPendingTimers(); });
  expect(text()).toContain(number(2));
});

it('voto dado noutro aparelho avisa e segue de onde ele deixou', async () => {
  await openDuel();
  await until(() => expect(text()).toContain(number(1)));
  override[`PUT ${DUEL}/votes/m1`] = () => { votes = { m1: 'b' }; revision = 5; return refusal('bench_duel_vote_conflict', 409, { duel: duel() })(); };
  await press(m.native_bench_duel_a_wins());
  await until(() => expect(text()).toContain(number(2)));
  expect(text()).toContain(m.native_bench_duel_other_device());
});

it('página que não abre mostra o motivo, segura o voto e deixa tentar de novo', async () => {
  override[`GET ${DUEL}/pages/p2`] = refusal('bench_io_error', 500, {}, 'disco cheio');
  await openDuel();
  await until(() => expect(text()).toContain(m.bench_mobile_duel_page_failed({ letra: 'B', motivo: 'disco cheio' })));
  await until(() => expect(pages()).toEqual(['p1']));
  for (const label of [m.native_bench_duel_a_wins(), m.native_bench_duel_b_wins(), m.native_bench_duel_tie()]) expect(button(label)?.disabled, label).toBe(true);
  override = {};
  await press(m.bench_mobile_retry());
  await press(m.native_bench_duel_tie());
  await until(() => expect(votes).toEqual({ m1: 'tie' }));
});

it('página que cai depois de abrir segura o voto até reabrir, também vista do outro lado', async () => {
  await openDuel();
  await until(() => expect(button(m.native_bench_duel_tie())?.disabled).toBe(false));
  await act(async () => (web.props.at(-1)!.onRenderProcessGone as () => void)());
  expect(button(m.native_bench_duel_tie())?.disabled).toBe(true);
  await press(m.bench_mobile_duel_page({ letra: 'B' }));
  await until(() => expect(pages()).toEqual(['p2']));
  expect(button(m.native_bench_duel_tie())?.disabled).toBe(true);
  await press(m.bench_mobile_duel_page({ letra: 'A' }));
  await until(() => expect(button(m.native_bench_duel_tie())?.disabled).toBe(false));
});

it('a revisão nova do evento relê o duelo sem reabrir a tela', async () => {
  await openDuel();
  await until(() => expect(text()).toContain(number(1)));
  votes = { m1: 'a', m2: 'tie' }; revision = 3;
  await feed({ duel: { run_id: 'r9', revision: 3 } });
  await until(() => expect(text()).toContain(number(3)));
  expect(calls('GET', DUEL)).toHaveLength(2);
});

it('com tudo votado revela os nomes, mostra o placar e deixa votar de novo com o aviso', async () => {
  votes = { m1: 'a', m2: 'b', m3: 'a' };
  await openDuel();
  await until(() => expect(text()).toContain(m.native_bench_duel_votes_in()));
  expect(text()).not.toContain('Alfa');
  await press(m.native_bench_duel_reveal());
  await until(() => expect(text()).toContain(m.native_bench_duel_won_one({ name: 'Alfa' })));
  expect(text()).toContain(duelScore({ wins: 1, ties: 0, losses: 1 }));
  expect(text()).toContain(benchElapsed(240));
  expect(text()).toContain(duelFailureLine({ asks: [] }, { ask: 'duel-sales', reason: 'page_missing' }));
  await press(m.native_bench_duel_see_ranking());
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'ranking' } });
  const shown = revision;
  await press(m.native_bench_duel_vote_again());
  await until(() => expect(text()).toContain(number(1)));
  expect(calls('POST', `${DUEL}/restart`).map((x) => x.body)).toEqual([{ revision: shown }]);
  expect(text()).toContain(m.native_bench_duel_seen());
  expect(text()).not.toContain('Alfa');
});

it('servidor sem navegador para desenhar diz por que não há imagem', async () => {
  votes = { m1: 'a', m2: 'b', m3: 'a' };
  override[`GET ${DUEL}/pages/p1/shot`] = refusal('bench_duel_no_image', 404);
  await openDuel();
  await until(() => expect(container.querySelectorAll('img')).toHaveLength(3));
  await act(async () => { container.querySelector('img')!.dispatchEvent(new Event('error')); });
  await until(() => expect(text()).toContain(m.native_bench_duel_no_image()));
});

it('duelo que não existe mais mostra o motivo', async () => {
  override[`GET ${DUEL}`] = refusal('bench_run_not_found', 404);
  await openDuel();
  await until(() => expect(text()).toContain(m.native_bench_duel_gone()));
  expect(button(m.orq_panel_retry())).toBeTruthy();
});

const RANKING = 'GET /api/bench/duels/ranking';
it('o ranking mostra a posição, a parte dos votos e quantos duelos; servidor antigo pede atualização', async () => {
  nav.params = { view: 'ranking' };
  override[RANKING] = refusal('not_found', 404);
  await render();
  await until(() => expect(text()).toContain(m.bench_mobile_duel_old_server()));
  override[RANKING] = json({ rows: [{ position: 1, name: 'Forte', harness: 'claude', engine: null, model: 'f', effort: null, pct: 67, duels: 3 }], votes: 3, unreadable: 0 });
  await press(m.orq_panel_retry());
  await until(() => expect(text()).toContain('Forte'));
  expect(text()).toContain(benchPct(67));
  expect(text()).toContain(duelCount(3));
});

it('ranking sem voto revelado explica como ele aparece, e o duelo ilegível não some calado', async () => {
  nav.params = { view: 'ranking' };
  override[RANKING] = json({ rows: [], votes: 0, unreadable: 1 });
  await render();
  await until(() => expect(text()).toContain(m.native_bench_duel_ranking_empty()));
  expect(text()).toContain(m.native_bench_duel_unreadable_one({ count: '1' }));
});

const OVERVIEW = 'GET /api/bench/overview';
const brief = (extra: object = {}) => ({ run_id: 'r9', created_ts: NOW - 60, phase: 'done', stage: 'voting', asks: ['Painel de vendas'], agents: 4,
  pages_done: 4, pages_total: 4, voted: 1, total: 6, ...extra });
const run = (extra: object = {}) => ({ run_id: 'r9', kind: 'duel', created_ts: NOW - 60, suite_name: 'r9', suite_path: '/runs/r9', state: 'running', total: 4, done: 2, failed: 0,
  running: [], cost_usd: 0, estimate_usd: null, competitors: [{ id: 'a', name: 'Alfa' }, { id: 'b', name: 'Beta' }], cases: ['duel-sales'], env: 'clean', error: null, ...extra });

it('a Bancada lista o duelo que falta votar e leva a ele e ao ranking', async () => {
  override[OVERVIEW] = json({ active: null, runs: [run({ state: 'done', done: 4 })], suites: [], duels: [brief()] });
  await render();
  await until(() => expect(text()).toContain('Painel de vendas'));
  expect(useAnchors.getState().onScreen).toContain('bench-duel');
  expect(text()).toContain(`${m.native_bench_duel_votes_left()} · ${m.native_bench_duel_votes_done({ n: '1', total: '6' })}`);
  // O duelo não é comparação: não entra na lista delas.
  expect(button('Alfa × Beta')).toBeUndefined();
  await press('Painel de vendas');
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'duel', run: 'r9' } });
  await press(m.native_bench_duel_ranking());
  expect(nav.push).toHaveBeenCalledWith({ pathname: '/config/bench', params: { server: 'casa', view: 'ranking' } });
});

it('o duelo andando conta páginas, sem gasto, e o Parar fala do duelo', async () => {
  override[OVERVIEW] = json({ active: run(), runs: [run()], suites: [], duels: [brief({ phase: 'running', stage: 'creating', pages_done: 2, voted: 0, total: 0 })] });
  await render();
  await until(() => expect(text()).toContain(benchDuelPagesReady(2, 4)));
  expect(text()).not.toContain('US$');
  await press(m.bench_mobile_stop());
  expect(text()).toContain(m.native_bench_duel_stop_title());
});

it('duelo interrompido diz o motivo e não procura tarefas de conjunto nenhum', async () => {
  const stuck = run({ state: 'interrupted', error: 'a máquina reiniciou' });
  override[OVERVIEW] = json({ active: null, interrupted: stuck, runs: [stuck], suites: [], duels: [brief({ phase: 'interrupted', stage: 'creating', pages_done: 2, voted: 0, total: 0 })] });
  await render();
  await until(() => expect(text()).toContain('a máquina reiniciou'));
  expect(text()).toContain(m.bench_mobile_continue_desktop());
  expect(sent.some((x) => x.path.startsWith('/api/bench/suites/'))).toBe(false);
});

it('duelo continuado no computador deixa de dizer que parou', async () => {
  const at = (phase: string) => json({ ...duel(), phase, stage: 'creating', matches: [] });
  override[`GET ${DUEL}`] = at('interrupted');
  await openDuel();
  await until(() => expect(text()).toContain(m.bench_mobile_duel_halted()));
  override[`GET ${DUEL}`] = at('running');
  await feed({ active: run() as unknown as BenchEvent['active'] });
  await until(() => expect(text()).not.toContain(m.bench_mobile_duel_halted()));
});

it('voto dado noutro aparelho relê a lista, e não as tarefas do conjunto', async () => {
  const cases = '/api/bench/suites/cases';
  override[OVERVIEW] = json({ active: null, runs: [run({ run_id: 'r1', kind: undefined, state: 'done', suite_path: '/suites/toy' })], suites: [], duels: [brief()] });
  override[`GET ${cases}`] = json({ suite: { path: '/suites/toy', name: 'Loja' }, run: { run_id: 'r1' }, review: [] });
  await render();
  await feed({ duel: { run_id: 'r9', revision: 1 } });
  await until(() => expect(calls('GET', cases).length).toBeGreaterThan(0));
  const [lists, suites] = [calls('GET', '/api/bench/overview').length, calls('GET', cases).length];
  await feed({ duel: { run_id: 'r9', revision: 2 } });
  await until(() => expect(calls('GET', '/api/bench/overview')).toHaveLength(lists + 1));
  expect(calls('GET', cases)).toHaveLength(suites);
});

it('servidor com bancada e sem duelo pede para atualizar', async () => {
  override[OVERVIEW] = json({ active: null, runs: [], suites: [] });
  await render();
  await until(() => expect(text()).toContain(m.bench_mobile_duel_old_server()));
  // Sem duelo para votar, a dica não tem o que apontar.
  expect(useAnchors.getState().onScreen).not.toContain('bench-duel');
});
