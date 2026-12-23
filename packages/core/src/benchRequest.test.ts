import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi } from './apiEnv';
import { benchReady, type BenchRunSummary } from './bench';
import {
  agentEfforts, agentFailure, agentVariant, benchDraftConflict, benchRequestFailure, benchRequestPageDownload, continueBenchRun, getBenchRequestChat, makeBenchVariant,
  newerBenchRequest, parseBenchDraft, parseBenchRequest, pickBenchRequest, requestAgents, requestBlock, requestCounts, requestHalt, requestLine, requestReady, requestReason,
  requestVerdict, restartBenchRequest, saveBenchRequestDraft, splitModels, startBenchRequest, type BenchAgentAccount, type BenchAgentEntry, type BenchAgentModel,
} from './benchRequest';
import { overwriteGetLocale } from './paraglide/runtime';
import * as m from './paraglide/messages';
import type { Server } from './servers';

const server: Server = { id: 'casa', label: 'casa', baseUrl: 'http://casa:8765', token: 'token-casa' };
const answer = (id: string, extra: object = {}) => ({
  id, state: 'done', step: null, since_ts: null, agent_s: 240, kind: 'text', text: `texto ${id}`, reason: null,
  competitor: { id: `c-${id}`, name: `Agente ${id}`, harness: 'codex', engine: null, model: 'm', effort: null }, usd: 0.5, usd_partial: false, ...extra,
});
const raw = (extra: object = {}) => ({
  run_id: 'r1', phase: 'done', stage: 'choosing', revision: 2, again: false, prompt: 'Escreva um aviso.', project: null, files: [], pick: null,
  answers: [answer('p1'), answer('p2', { kind: 'page', text: null }), answer('p3', { state: 'failed', reason: 'answer_missing', text: null, kind: null })], ...extra,
});
const revealed = (pick: object, extra: object = {}) => parseBenchRequest(raw({ stage: 'revealed', pick, ...extra }));
const agent = (id: string, extra: Partial<BenchAgentEntry> = {}): BenchAgentEntry => ({ id, name: id, harness: 'claude', model: `m-${id}`, effort: null, account: null, engine: null, ...extra });
const model = (label: string, efforts: string[] = []): BenchAgentModel => ({ value: label.toLowerCase().replace(/ /g, '-'), label, efforts });
const refused = (code: string, params: object = {}, status = 409) => Object.assign(new Error('x'), { status, code, envelope: { code, msg: 'x', params } });

let reply: () => Response;
let fetcher: ReturnType<typeof vi.fn>;
const json = (data: unknown, status = 200) => () => new Response(JSON.stringify(data), { status });
const sent = () => {
  const [url, init] = fetcher.mock.calls.at(-1)! as [string, RequestInit | undefined];
  return { path: new URL(String(url)).pathname, method: init?.method ?? 'GET', body: typeof init?.body === 'string' ? JSON.parse(init.body) as unknown : null };
};

beforeEach(() => {
  overwriteGetLocale(() => 'pt');
  configureApi({ getBaseUrl: () => server.baseUrl, getToken: () => server.token, onUnauthorized: vi.fn(), origin: null, createEventSource: vi.fn() });
  reply = json(raw());
  fetcher = vi.fn(async () => reply());
  vi.stubGlobal('fetch', fetcher);
});
afterEach(() => vi.unstubAllGlobals());

describe('leitura', () => {
  it('campo ausente ou de outro tipo vira o padrão, e a letra é a ordem do servidor', () => {
    expect(parseBenchRequest(null)).toMatchObject({ run_id: '', stage: 'creating', revision: 0, answers: [], pick: null, project: null, files: [] });
    const request = parseBenchRequest({ run_id: 'r', stage: 'choosing', answers: [{ id: 'p1', state: 'future', kind: 'video' }, 'junk', { id: 'p2', state: 'done' }] });
    expect(request.answers.map((a) => [a.id, a.letter, a.state, a.kind])).toEqual([['p1', 'A', 'queue', null], ['p2', 'B', 'done', null]]);
  });

  it('nome, motivo e escolha que cheguem antes da hora não entram', () => {
    for (const stage of ['creating', 'choosing']) {
      const request = parseBenchRequest(raw({ stage, pick: { choice: 'answer', answer: 'p1' } }));
      expect(request.pick, stage).toBeNull();
      expect(request.answers.every((a) => a.competitor === null && a.reason === null && a.usd === null), stage).toBe(true);
      expect(JSON.stringify(request), stage).not.toContain('Agente p1');
    }
    expect(parseBenchRequest(raw({ stage: 'creating' })).answers[0]).toMatchObject({ kind: null, text: '' });
  });

  it('entre duas leituras vale a de maior revisão', () => {
    const [old, fresh] = [parseBenchRequest(raw({ revision: 2 })), parseBenchRequest(raw({ revision: 3 }))];
    expect(newerBenchRequest(old, fresh)).toBe(fresh);
    expect(newerBenchRequest(fresh, old)).toBe(fresh);
    expect(newerBenchRequest(null, old)).toBe(old);
  });

  it('o rascunho de antes do pedido livre não tem id para começar', () => {
    expect(parseBenchDraft({ revision: 4, new_run: { competitors: ['a'] } })).toEqual({
      revision: 4, request_id: null, run_competitors: ['a'], request: { competitors: [], text: '', project: null, files: [] },
    });
  });
});

describe('chamadas', () => {
  it('escolher uma resposta manda o id dela; empate e nenhuma mandam só a escolha', async () => {
    await pickBenchRequest(server, 'r1', { choice: 'answer', answer: 'p1' });
    expect(sent()).toEqual({ path: '/api/bench/requests/r1/pick', method: 'POST', body: { choice: 'answer', answer: 'p1' } });
    await pickBenchRequest(server, 'r1', { choice: 'none', answer: null });
    expect(sent().body).toEqual({ choice: 'none' });
    await restartBenchRequest(server, 'r1', 7);
    expect(sent()).toEqual({ path: '/api/bench/requests/r1/restart', method: 'POST', body: { revision: 7 } });
    await continueBenchRun(server, 'r1');
    expect(sent()).toMatchObject({ path: '/api/bench/runs/r1/continue', method: 'POST' });
  });

  it('começar usa o id do rascunho e deixa de fora o que não foi escolhido', async () => {
    reply = json({ run_id: 'r9' }, 202);
    await expect(startBenchRequest(server, 'req-1', { competitors: ['a', 'b'], text: ' oi ', project: null, files: [] })).resolves.toBe('r9');
    expect(sent()).toEqual({ path: '/api/bench/requests', method: 'POST', body: { request_id: 'req-1', competitors: ['a', 'b'], text: 'oi' } });
    await startBenchRequest(server, 'req-1', { competitors: ['a', 'b'], text: 'oi', project: '/p/loja', files: [{ file: 'u1.png', name: 'foto.png' }] });
    expect(sent().body).toMatchObject({ project: '/p/loja', files: [{ file: 'u1.png', name: 'foto.png' }] });
    reply = json({});
    await expect(startBenchRequest(server, 'req-1', { competitors: ['a', 'b'], text: 'oi', project: null, files: [] })).rejects.toThrow();
  });

  it('a conversa vem como lista mesmo quando o servidor não guardou nada', async () => {
    reply = json({});
    await expect(getBenchRequestChat(server, 'r1', 'p1')).resolves.toEqual([]);
    expect(sent().path).toBe('/api/bench/requests/r1/answers/p1/chat');
  });

  it('a página para baixar é a que o agente escreveu, e a URL não leva o token', () => {
    const url = new URL(benchRequestPageDownload(server, 'r1', 'p 1'));
    expect([url.pathname, url.searchParams.get('raw')]).toEqual(['/api/bench/duels/r1/pages/p%201', '1']);
    expect(url.href).not.toContain(server.token);
  });

  it('gravar sobre rascunho de outro aparelho devolve o de agora', async () => {
    reply = json({ detail: { code: 'bench_draft_conflict', msg: 'x', params: { draft: { revision: 9, ask_request_id: 'req-9' } } } }, 409);
    const failure = await saveBenchRequestDraft(server, 3, { competitors: [], text: 'oi', project: null, files: [] }).catch((e: unknown) => e);
    expect(sent()).toMatchObject({ path: '/api/bench/draft', method: 'PUT', body: { expected_revision: 3, new_request: { text: 'oi' } } });
    expect(benchDraftConflict(failure)).toMatchObject({ revision: 9, request_id: 'req-9' });
    expect(benchDraftConflict(new Error('sem rede'))).toBeNull();
  });
});

describe('agentes', () => {
  const roster = ['a', 'b', 'c', 'd', 'e'].map((id) => agent(id));
  const draft = (competitors: string[], run: string[] = []) => parseBenchDraft({ new_request: { competitors }, new_run: { competitors: run } });

  it('sem escolha, os da Nova comparação completados até quatro; quem saiu da lista não volta', () => {
    expect(requestAgents(draft(['b', 'x', 'a']), roster)).toEqual(['b', 'a']);
    expect(requestAgents(draft([], ['e', 'x', 'c']), roster)).toEqual(['e', 'c', 'a', 'b']);
    expect(requestAgents(draft([]), roster, ['d'])).toEqual(['d', 'a', 'b', 'c']);
  });

  it('trocar o modelo guarda a conta e o esforço quando ainda servem', () => {
    const accounts: BenchAgentAccount[] = [{ value: '/c/um', label: 'um', isDefault: false, query: '/c/um' }];
    const old = agent('a', { effort: 'high', account: '/c/um' });
    expect(agentVariant(old, { kind: 'model', harness: 'claude', model: model('Opus 9', ['low', 'high']) }, '', accounts))
      .toMatchObject({ model: 'opus-9', effort: 'high', account: '/c/um', account_label: 'um', from: 'a' });
    expect(agentVariant(old, { kind: 'model', harness: 'codex', model: model('Sol 1', ['low']) }, '', accounts)).toMatchObject({ harness: 'codex', effort: null, account: null, from: null });
    expect(agentVariant(null, { kind: 'effort', effort: 'high' }, '', accounts)).toBeNull();
  });

  it('só oferece os níveis que o modelo tem, na ordem', () => {
    expect(agentEfforts('claude', model('Opus 9', ['high', 'low', 'estranho']))).toEqual(['low', 'high']);
    expect(agentEfforts('antigravity', model('Neon'))).toEqual([]);
  });

  it('o agente criado aparece sem reler a lista', async () => {
    reply = json({ id: 'novo', name: 'Opus 9' });
    const variant = agentVariant(agent('a'), { kind: 'model', harness: 'claude', model: model('Opus 9') }, '', [])!;
    await expect(makeBenchVariant(server, variant, agent('a'))).resolves.toMatchObject({ id: 'novo', name: 'Opus 9', harness: 'claude', model: 'opus-9' });
    expect(sent()).toMatchObject({ path: '/api/bench/competitors/variant', method: 'POST' });
  });

  it('de cada família ficam a versão mais nova e as que já estão no pedido', () => {
    const models = ['Opus 5.10', 'Opus 5.6', 'Opus 5.5', 'Neon'].map((label) => model(label));
    const { now, before } = splitModels(models, ['opus-5.5']);
    expect(now.map((x) => x.label)).toEqual(['Opus 5.10', 'Opus 5.5', 'Neon']);
    expect(before.map((x) => x.label)).toEqual(['Opus 5.6']);
  });
});

describe('frases e travas', () => {
  it('só vai com texto dentro do limite e dois agentes', () => {
    expect([requestBlock('  ', ['a', 'b']), requestBlock('oi', ['a']), requestBlock('oi', ['a', 'b'])]).toEqual(['empty', 'agents', null]);
    // O limite do servidor é em caracteres: um emoji conta um.
    expect([requestBlock('😀'.repeat(8000), ['a', 'b']), requestBlock('a'.repeat(8001), ['a', 'b'])]).toEqual([null, 'long']);
  });

  it('conta as prontas e diz quem ganhou, o empate e o nenhuma', () => {
    expect(requestReady(parseBenchRequest(raw()))).toBe(benchReady(2, 3));
    expect(requestVerdict(revealed({ choice: 'answer', answer: 'p2' }))).toBe(m.native_bench_request_won({ name: 'Agente p2' }));
    expect(requestVerdict(revealed({ choice: 'tie' }))).toBe(m.native_bench_request_tie());
    expect(requestVerdict(revealed({ choice: 'none' }))).toBe(m.native_bench_request_none());
  });

  it('entra no ranking só quando havia com quem comparar', () => {
    expect([requestCounts(revealed({ choice: 'answer', answer: 'p1' })), requestCounts(revealed({ choice: 'none' }))]).toEqual([true, false]);
    expect(requestCounts(revealed({ choice: 'answer', answer: 'p1' }, { answers: [answer('p1'), answer('p2', { state: 'failed' })] }))).toBe(false);
  });

  it('a linha da lista diz em que pé o pedido está', () => {
    const line = (extra: object) => requestLine({ run_id: 'r', created_ts: 0, phase: 'running', stage: 'creating', title: 't', agents: 4, answers_done: 1, picked: null, ...extra });
    expect(line({})).toBe(benchReady(1, 4));
    expect(line({ phase: 'interrupted' })).toBe(m.bench_mobile_interrupted());
    expect(line({ phase: 'done', stage: 'choosing' })).toBe(m.native_bench_request_to_pick());
    expect(line({ phase: 'done', stage: 'revealed', picked: { choice: 'answer', name: 'Alfa', harness: 'codex' } })).toBe(m.native_bench_request_won({ name: 'Alfa' }));
  });

  it('o motivo da falha aparece depois da escolha', () => {
    expect(requestReason(revealed({ choice: 'none' }).answers[2])).toBe(m.bench_request_reason_missing());
    expect(requestReason(parseBenchRequest(raw()).answers[2])).toBe('');
  });

  it('parado no meio diz por quê; andando ou pronto, nada', () => {
    const at = (phase: string, stage = 'creating') => parseBenchRequest(raw({ phase, stage }));
    const run = { run_id: 'r1', error: 'a máquina reiniciou' } as BenchRunSummary;
    expect(requestHalt(at('interrupted'), run)).toEqual({ title: m.native_bench_request_halted(), why: 'a máquina reiniciou' });
    expect(requestHalt(at('stopped'), null)).toEqual({ title: m.native_bench_request_stopped(), why: '' });
    expect([requestHalt(at('running'), run), requestHalt(at('done', 'choosing'), run)]).toEqual([null, null]);
  });

  it('a recusa traz o pedido de agora, e a rota que falta pede para atualizar', () => {
    const conflict = benchRequestFailure(refused('bench_duel_vote_conflict', { duel: raw({ stage: 'revealed', revision: 5, pick: { choice: 'tie' } }) }));
    expect(conflict).toMatchObject({ text: m.native_bench_request_other_device(), request: { revision: 5, pick: { choice: 'tie' } } });
    expect(benchRequestFailure(refused('not_found', {}, 404))).toEqual({ text: m.native_bench_request_old_server(), request: null });
    expect(benchRequestFailure(refused('bench_run_not_found', {}, 404)).text).toBe(m.native_bench_request_gone());
    expect(agentFailure(refused('not_found', {}, 404))).toBe(m.native_bench_agent_old_server());
  });
});
