import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi } from './apiEnv';
import { overwriteGetLocale } from './paraglide/runtime';
import * as m from './paraglide/messages';
import type { Server } from './servers';
import {
  benchDuelFailure, benchDuelShot, benchDuelShotState, duelAskTitle, duelCost, duelFailureLine, duelLastVoted, duelNext, duelScore, duelVerdict,
  fetchBenchDuelPage, newerBenchDuel, parseBenchDuel, parseBenchDuelRanking, restartBenchDuel, undoBenchDuelVote, voteBenchDuel,
} from './benchDuel';

const server: Server = { id: 'casa', label: 'casa', baseUrl: 'http://casa:8765', token: 'token-casa' };
const pair = (id: string, vote: string | null = null) => ({ id, ask: 'duel-sales', a: `${id}-a`, b: `${id}-b`, vote });
const agent = (id: string, position: number, extra: object = {}) => ({
  competitor: { id, name: `Agente ${id}`, harness: 'codex', engine: null, model: 'm', effort: null }, position, wins: 1, ties: 0, losses: 1, points: 1,
  agent_s: 240, usd: 0.5, usd_partial: false, pages: [{ ask: 'duel-sales', page: `pg-${id}` }], failed: [], thumb: `pg-${id}`, ...extra,
});
const raw = (extra: object = {}) => ({
  run_id: 'r1', phase: 'done', stage: 'voting', revision: 3, voted: 1, total: 3, asks: [{ id: 'duel-sales', title: 'Painel', prompt: 'Faça.', pages: ['p1', 'p2'], failed: 1 }],
  matches: [pair('m1', 'tie'), pair('m2'), pair('m3')], last_vote: 'm1', results: null, ...extra,
});
const revealed = (results: object[], asks = 1) => parseBenchDuel(raw({ stage: 'revealed', results, asks: Array.from({ length: asks }, (_, i) => ({ id: `k${i}`, title: `P${i}` })) }));

let reply: () => Response;
let fetcher: ReturnType<typeof vi.fn>;
const json = (data: unknown, status = 200) => () => new Response(JSON.stringify(data), { status });
const sent = () => { const [url, init] = fetcher.mock.calls.at(-1)! as [string, RequestInit]; return { url: String(url), init }; };

beforeEach(() => {
  overwriteGetLocale(() => 'pt');
  configureApi({ getBaseUrl: () => server.baseUrl, getToken: () => server.token, onUnauthorized: vi.fn(), origin: null, createEventSource: vi.fn() });
  reply = json(raw());
  fetcher = vi.fn(async () => reply());
  vi.stubGlobal('fetch', fetcher);
});
afterEach(() => vi.unstubAllGlobals());

describe('leitura', () => {
  it('campo ausente ou de outro tipo vira o padrão; o duelo sem as duas páginas sai', () => {
    const duel = parseBenchDuel({ run_id: 'r', matches: [{ id: 'm1', ask: 'x', a: 'p1', b: 'p2', vote: 'future' }, { id: 'm2', a: 'p1' }, 'junk'], asks: 'nope' });
    expect(duel).toMatchObject({ run_id: 'r', phase: 'unknown', stage: 'creating', revision: 0, voted: 0, total: 1, asks: [], results: null });
    expect(duel.matches.map((x) => [x.id, x.vote])).toEqual([['m1', null]]);
    expect(parseBenchDuel(null)).toMatchObject({ run_id: '', matches: [], results: null });
    expect([parseBenchDuel(raw()).again, parseBenchDuel(raw({ again: true })).again]).toEqual([false, true]);
  });

  it('nome que chegue antes da revelação não entra', () => {
    for (const stage of ['creating', 'voting', 'counted']) {
      const duel = parseBenchDuel(raw({ stage, results: [agent('a', 1)] }));
      expect(duel.results, stage).toBeNull();
      expect(JSON.stringify(duel), stage).not.toContain('Agente a');
    }
  });

  it('o resultado vem por colocação, com a página do cartão', () => {
    const [first, second] = revealed([agent('b', 2, { thumb: null, pages: [], agent_s: 0, usd: null }), agent('a', 1, { thumb: undefined })]).results!;
    expect([first.competitor.id, first.thumb]).toEqual(['a', 'pg-a']);
    expect([second.thumb, second.agent_s, second.usd]).toEqual([null, null, null]);
  });

  it('o ranking diz quantos duelos ficaram de fora', () => {
    const board = parseBenchDuelRanking({ rows: [{ position: 1, name: 'Forte', harness: 'claude', model: 'f', effort: 'high', pct: 67, duels: 3 }, null], votes: 3, unreadable: 1 });
    expect(board.rows).toEqual([{ position: 1, name: 'Forte', harness: 'claude', engine: null, model: 'f', effort: 'high', pct: 67, duels: 3 }]);
    expect([board.votes, board.unreadable]).toEqual([3, 1]);
    expect(parseBenchDuelRanking({})).toEqual({ rows: [], votes: 0, unreadable: 0 });
  });
});

describe('votação', () => {
  it('o próximo é o primeiro sem voto e só o último voto a chegar se desfaz', () => {
    const duel = parseBenchDuel(raw({ matches: [pair('m1', 'a'), pair('m2', 'b'), pair('m3')], last_vote: 'm1' }));
    expect([duelNext(duel)?.match.id, duelNext(duel)?.number, duelLastVoted(duel)?.id]).toEqual(['m3', 3, 'm1']);
    const none = parseBenchDuel(raw({ matches: [pair('m1')], last_vote: null }));
    expect(duelLastVoted(none)).toBeNull();
    expect(duelNext(parseBenchDuel(raw({ matches: [pair('m1', 'a')] })))).toBeNull();
  });

  it('votar, desfazer e votar de novo chamam a rota do duelo', async () => {
    await voteBenchDuel(server, 'r1', 'm2', 'tie');
    expect([sent().url, sent().init.method, sent().init.body]).toEqual(['http://casa:8765/api/bench/duels/r1/votes/m2', 'PUT', '{"choice":"tie"}']);
    await undoBenchDuelVote(server, 'r1', 'm2');
    expect([sent().url, sent().init.method]).toEqual(['http://casa:8765/api/bench/duels/r1/votes/m2', 'DELETE']);
    await restartBenchDuel(server, 'r1', 9);
    expect([sent().url, sent().init.method, sent().init.body]).toEqual(['http://casa:8765/api/bench/duels/r1/restart', 'POST', '{"revision":9}']);
  });

  it('o voto recusado traz o duelo como o outro aparelho deixou', async () => {
    reply = json({ detail: { code: 'bench_duel_vote_conflict', msg: 'x', params: { duel: raw({ revision: 8, voted: 2 }) } } }, 409);
    const failure = await voteBenchDuel(server, 'r1', 'm2', 'a').then(() => null, benchDuelFailure);
    expect(failure?.text).toBe(m.native_bench_duel_other_device());
    expect([failure?.duel?.revision, failure?.duel?.voted]).toEqual([8, 2]);
  });

  it('entre duas respostas vale a de revisão maior', () => {
    const [older, newer] = [parseBenchDuel(raw({ revision: 3 })), parseBenchDuel(raw({ revision: 4 }))];
    expect(newerBenchDuel(older, newer)).toBe(newer);
    expect(newerBenchDuel(newer, older)).toBe(newer);
    expect(newerBenchDuel(null, older)).toBe(older);
    expect(newerBenchDuel(null, null)).toBeNull();
  });

  it('cada falha diz o que houve; rota desconhecida é servidor antigo', () => {
    const text = (status: number, code?: string, msg?: string) => benchDuelFailure(Object.assign(new Error('cru'), { status, code, envelope: { msg } })).text;
    expect(text(404, 'not_found')).toBe(m.bench_mobile_duel_old_server());
    expect(text(404)).toBe(m.bench_mobile_duel_old_server());
    expect(text(404, 'bench_run_not_found')).toBe(m.native_bench_duel_gone());
    expect(text(409, 'bench_duel_stale')).toBe(m.native_bench_duel_changed());
    expect(text(500, 'bench_io', 'disco cheio')).toBe('disco cheio');
    expect(text(500)).toBe('cru');
  });
});

describe('página', () => {
  it('o HTML vem com o token no cabeçalho, nunca no endereço', async () => {
    reply = () => new Response('<p>oi</p>');
    expect(await fetchBenchDuelPage(server, 'r1', 'pg-1')).toBe('<p>oi</p>');
    expect(sent().url).toBe('http://casa:8765/api/bench/duels/r1/pages/pg-1');
    expect(new Headers(sent().init.headers).get('authorization')).toBe('Bearer token-casa');
    expect(benchDuelShot(server, 'r1', 'pg-1').uri).toBe('http://casa:8765/api/bench/duels/r1/pages/pg-1/shot?width=1280&top=1');
    reply = json({ detail: { code: 'bench_not_found', msg: 'a página não está mais no disco', params: {} } }, 404);
    await expect(fetchBenchDuelPage(server, 'r1', 'pg-1')).rejects.toMatchObject({ status: 404, code: 'bench_not_found' });
    reply = () => { throw new TypeError('Network request failed'); };
    await expect(fetchBenchDuelPage(server, 'r1', 'pg-1')).rejects.toThrow(m.chat_historico_sem_resposta());
  });

  it('a imagem que falhou diz se adianta tentar de novo', async () => {
    const state = () => benchDuelShotState(server, 'r1', 'pg-1');
    reply = json({ detail: { code: 'bench_duel_no_image', msg: 'x', params: {} } }, 404);
    expect(await state()).toBe('unsupported');
    reply = json({ detail: { code: 'bench_duel_image_failed', msg: 'x', params: {} } }, 503);
    expect(await state()).toBe('failed');
    reply = () => new Response('png');
    expect(await state()).toBe('ready');
    reply = () => { throw new TypeError('sem rede'); };
    expect(await state()).toBe('failed');
  });
});

describe('frases', () => {
  it('quem ganhou sozinho leva o nome, no singular ou no plural dos pedidos', () => {
    const rows = [agent('a', 1), agent('b', 2)];
    expect(duelVerdict(revealed(rows))).toBe(m.native_bench_duel_won_one({ name: 'Agente a' }));
    expect(duelVerdict(revealed(rows, 2))).toBe(m.native_bench_duel_won_many({ name: 'Agente a' }));
  });

  it('empate no topo diz os nomes, e empate geral diz que foi entre todos', () => {
    expect(duelVerdict(revealed([agent('a', 1), agent('b', 1), agent('c', 3)])))
      .toBe(m.native_bench_duel_top_tied({ names: m.bench_mobile_and({ a: 'Agente a', b: 'Agente b' }) }));
    expect(duelVerdict(revealed(['a', 'b', 'c', 'd'].map((id) => agent(id, 1))))).toBe(m.native_bench_duel_all_tied_four());
  });

  it('sem duelo nenhum ninguém ficou na frente', () => {
    expect(duelVerdict(revealed([agent('a', 1, { wins: 0, losses: 0 }), agent('b', 1, { wins: 0, losses: 0 })]))).toBe(m.native_bench_duel_undecided());
  });

  it('o placar mostra só o que houve, com o número certo', () => {
    expect(duelScore({ wins: 1, ties: 0, losses: 2 })).toBe(`${m.native_bench_duel_win_one({ count: '1' })}, ${m.native_bench_duel_loss_many({ count: '2' })}`);
    expect(duelScore({ wins: 0, ties: 0, losses: 0 })).toBe(m.native_bench_duel_no_vote());
  });

  it('custo sem preço conhecido não vira zero, e o incompleto é o mínimo', () => {
    expect(duelCost({ usd: null, usd_partial: true })).toBeNull();
    expect(duelCost({ usd: 0.5, usd_partial: false })).toBe('US$ 0,50');
    expect(duelCost({ usd: 0.5, usd_partial: true })).toBe(m.bench_mobile_cost_at_least({ valor: 'US$ 0,50' }));
  });

  it('pedido conhecido sai no idioma do app; motivo desconhecido sai como veio', () => {
    expect(duelAskTitle('duel-sales', 'Painel')).toBe(m.native_bench_duel_ask_sales());
    expect([duelAskTitle('own', 'Meu pedido'), duelAskTitle('own', '')]).toEqual(['Meu pedido', 'own']);
    const duel = parseBenchDuel(raw());
    expect(duelFailureLine(duel, { ask: 'duel-sales', reason: 'page_missing' })).toBe(`${m.native_bench_duel_ask_sales()}: ${m.native_bench_duel_reason_missing()}`);
    expect(duelFailureLine(duel, { ask: 'own', reason: 'novo' })).toBe('own: novo');
  });
});
