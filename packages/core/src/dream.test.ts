import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import * as m from './paraglide/messages';
import { dismissDreamSuggestion, dreamCallLabel, dreamCallParts, dreamCallTitle, dreamDroppedText, dreamErrorText, dreamFactsText, dreamFailure, dreamFileChanges,
  dreamerMissingText, dreamFirstMatch, dreamLineDiff, dreamNextText, dreamNothingToUndo, dreamOnlyDropped, getDreamRuns, dreamProgressLines, dreamRowState, dreamRunWhen, dreamSpan, dreamUncounted, dreamUndoFailures, getDreamCall, getDreamCalls,
  getDreamConfig, getDreamRun, getDreamStatus, parseDreamCap, pickDreamer, putDreamConfig, putDreamProject, putDreamProjects, startDream, stopDream, undoDreamRun, validDreamHour,
  type DreamConfig, type DreamMachine, type DreamProgress, type DreamProject } from './dream';

it('dá nome às chamadas pela entrada que o analisador leu', () => {
  const labels = ['s0-p0.txt', 's0-p1.txt', 's1-p0.txt', 'memory-vps-2.txt', 'organizer'];
  const parts = dreamCallParts(labels);
  expect(dreamCallLabel('s0-p1.txt', parts)).toEqual({ kind: 'conversation', n: 1, part: 2 });
  expect(dreamCallLabel('s1-p0.txt', parts)).toEqual({ kind: 'conversation', n: 2, part: null });
  expect(dreamCallLabel('memory-casa-dev-0.txt')).toEqual({ kind: 'notes', machine: 'casa-dev' });
  expect(dreamCallTitle(dreamCallLabel('organizer'))).toBe(m.dream_call_organizer());
  expect(dreamCallTitle(dreamCallLabel('memory-vps-2.txt'), (x) => x.toUpperCase())).toBe(m.dream_call_notes_from({ machine: 'VPS' }));
  expect(dreamCallLabel('estranho')).toEqual({ kind: 'other', label: 'estranho' });
});

it('lê o início da rodada do run_id em UTC e mostra no horário local', () => {
  // estavel: o fuso do processo é fixado em vitest.config.ts (America/Sao_Paulo)
  expect(dreamRunWhen('20261115-115314-5081')).toBe('15/11 08:53');
  expect(dreamRunWhen('torto')).toBe('torto');
});

it('mostra o andamento: projeto N de M, conversa X de Y e erro em frase', () => {
  const row = (id: string, status: DreamProgress['projects'][number]['status'], extra = {}) =>
    ({ id, name: id, status, calls_total: 0, calls_done: 0, cost_usd: 0, error: null, notes: null, ...extra });
  const p: DreamProgress = { run_id: 'r', started_at: '', last_activity_at: '', spent_usd: 0, stopping: false, current: 1, projects: [
    row('app', 'failed', { error: 'dream_peer_failed: jefferson-felizardo' }),
    row('hangar', 'analyzing', { calls_total: 86, calls_done: 33 }),
    row('loja', 'queued'),
    row('vazio', 'skipped'),
  ] };
  const lines = dreamProgressLines(p);
  expect(lines).toMatchObject({ n: 2, total: 3, project: 'hangar' });
  expect(lines.detail).toBe(m.dream_progress_analyzing({ project: 'hangar', done: 34, total: 85 }));
  // Entre um projeto e outro, o que falhou conta como passado, no número e na barra.
  expect(dreamProgressLines({ ...p, current: null, projects: [p.projects[0], row('loja', 'queued')] }))
    .toEqual({ n: 2, total: 2, project: null, detail: '', fraction: 0.5 });
  expect(dreamRowState(p, 'hangar')).toEqual({ text: m.dream_row_running({ done: 34, total: 85 }), tone: 'active' });
  expect(dreamRowState(p, 'loja')).toEqual({ text: m.dream_row_queued(), tone: 'muted' });
  expect(dreamRowState(p, 'app')).toEqual({ text: m.dream_error_dream_peer_failed({ detail: 'jefferson-felizardo' }), tone: 'error' });
  expect(dreamRowState(p, 'vazio')).toBeNull();
  expect(dreamRowState(null, 'hangar')).toBeNull();
  expect([dreamSpan(8000), dreamSpan(11 * 60_000), dreamSpan(65 * 60_000)]).toEqual(['8 s', '11 min', '1 h 05 min']);
});

const server = { id: 'test', label: 'Servidor', baseUrl: 'https://dream.test', token: 'owner' };
beforeEach(() => {
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

it('chama cada rota no servidor escolhido com o token dele', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch');
  const calls = [
    [() => getDreamConfig(server), 'GET', '/api/dream/config', undefined],
    [() => putDreamConfig(server, { month_cap_usd: null, machine: 'vps' }), 'PUT', '/api/dream/config', { month_cap_usd: null, machine: 'vps' }],
    [() => getDreamStatus(server), 'GET', '/api/dream/status', undefined],
    [() => startDream(server), 'POST', '/api/dream/run', {}],
    [() => startDream(server, 'git:x/y'), 'POST', '/api/dream/run', { project: 'git:x/y' }],
    [() => getDreamRun(server, 'r/1'), 'GET', '/api/dream/runs/r%2F1', undefined],
    [() => undoDreamRun(server, 'r/1'), 'POST', '/api/dream/runs/r%2F1/undo', undefined],
    [() => undoDreamRun(server, 'r/1', 'git:x/y'), 'POST', '/api/dream/runs/r%2F1/undo?project=git%3Ax%2Fy', undefined],
    [() => putDreamProject(server, 'dir:vps/a b', { alias_of: 'git:x' }), 'PUT', '/api/dream/project?id=dir%3Avps%2Fa%20b', { alias_of: 'git:x' }],
    [() => putDreamProjects(server, ['memory:a', 'memory:b'], { mode: 'account' }), 'PUT', '/api/dream/projects', { ids: ['memory:a', 'memory:b'], mode: 'account' }],
    [() => dismissDreamSuggestion(server, 2), 'POST', '/api/dream/suggestions/dismiss', { index: 2 }],
    [() => stopDream(server), 'POST', '/api/dream/stop', undefined],
    [() => getDreamCalls(server, 'r1', 'git:x/y'), 'GET', '/api/dream/runs/r1/calls?project=git%3Ax%2Fy', undefined],
    [() => getDreamCall(server, 'r1', 'git:x/y', 3), 'GET', '/api/dream/runs/r1/calls/3?project=git%3Ax%2Fy', undefined],
  ] as const;
  for (const [call, method, path, body] of calls) {
    fetch.mockResolvedValueOnce(new Response('{}'));
    await call();
    const [url, init] = fetch.mock.calls.at(-1)!;
    expect(url).toBe(`https://dream.test${path}`);
    expect(init?.method ?? 'GET').toBe(method);
    expect(init?.body ? JSON.parse(String(init.body)) : undefined).toEqual(body);
    expect(new Headers(init?.headers).get('Authorization')).toBe('Bearer owner');
  }
});

it('servidor antigo sem a rota em lote recebe um pedido por projeto, em sequência', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch')
    .mockResolvedValueOnce(new Response('{"detail":"Not Found"}', { status: 404 }))
    .mockResolvedValueOnce(new Response('{"ok":true}'))
    .mockResolvedValueOnce(new Response('{"ok":true}'));
  expect(await putDreamProjects(server, ['memory:a', 'memory:b'], { enabled: false })).toEqual({ ok: true, changed: 2 });
  expect(fetch.mock.calls.map(([url, init]) => [url, init?.method, JSON.parse(String(init?.body))])).toEqual([
    ['https://dream.test/api/dream/projects', 'PUT', { ids: ['memory:a', 'memory:b'], enabled: false }],
    ['https://dream.test/api/dream/project?id=memory%3Aa', 'PUT', { enabled: false }],
    ['https://dream.test/api/dream/project?id=memory%3Ab', 'PUT', { enabled: false }],
  ]);
  fetch.mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'dream_running', msg: 'dream_running', params: {} } }), { status: 409 }));
  await expect(putDreamProjects(server, ['memory:a'], { mode: 'key' })).rejects.toMatchObject({ status: 409, applied: 0 });
  expect(fetch).toHaveBeenCalledTimes(4);
});

it('servidor antigo: falha no meio diz quantos projetos já foram gravados', async () => {
  vi.spyOn(globalThis, 'fetch')
    .mockResolvedValueOnce(new Response('{"detail":"Not Found"}', { status: 404 }))
    .mockResolvedValueOnce(new Response('{"ok":true}'))
    .mockResolvedValueOnce(new Response('{"detail":"boom"}', { status: 500 }));
  await expect(putDreamProjects(server, ['memory:a', 'memory:b', 'memory:c'], { enabled: true })).rejects.toMatchObject({ status: 500, applied: 1 });
});

it('manda em lotes de até 1000 ids e soma o que o servidor diz que mudou', async () => {
  const ids = Array.from({ length: 2001 }, (_, i) => `memory:${i}`);
  const fetch = vi.spyOn(globalThis, 'fetch')
    .mockResolvedValueOnce(new Response('{"ok":true,"changed":990}'))
    .mockResolvedValueOnce(new Response('{"ok":true,"changed":1000}'))
    .mockResolvedValueOnce(new Response('{"ok":true,"changed":1}'));
  expect(await putDreamProjects(server, ids, { mode: 'key' })).toEqual({ ok: true, changed: 1991 });
  expect(fetch.mock.calls.map(([, init]) => JSON.parse(String(init?.body)).ids.length)).toEqual([1000, 1000, 1]);

  fetch.mockResolvedValueOnce(new Response('{"ok":true,"changed":1000}'))
    .mockResolvedValueOnce(new Response('{"detail":"Not Found"}', { status: 404 }));
  await expect(putDreamProjects(server, ids.slice(0, 1500), { enabled: false })).rejects.toMatchObject({ status: 404, applied: 1000 });
  expect(fetch).toHaveBeenCalledTimes(5);
});

it('traduz o código antes do primeiro dois-pontos e passa o resto como detalhe', () => {
  expect(dreamErrorText('dream_memory_changed: vps, notebook')).toBe(m.dream_error_dream_memory_changed({ detail: 'vps, notebook' }));
  expect(dreamErrorText('dream_running')).toBe(m.dream_error_dream_running());
  expect(dreamErrorText('dream_record_unreadable')).toBe(m.dream_error_dream_record_unreadable());
  expect(dreamErrorText('dream_io: disco cheio')).toBe(m.dream_error_generic({ detail: 'dream_io: disco cheio' }));
  expect(dreamErrorText('sem código')).toBe(m.dream_error_generic({ detail: 'sem código' }));
});

it('mostra o motivo da recusa e o da IA da Memória junto da frase do código', () => {
  expect(dreamErrorText('dream_no_budget: memory_ai: cut')).toBe(`${m.dream_error_dream_no_budget()} (${m.dream_memory_ai_cut()})`);
  expect(dreamErrorText('dream_rejected: sem JSON; memory_ai: provider')).toBe(`${m.dream_error_dream_rejected()} (sem JSON; ${m.dream_memory_ai_provider()})`);
  expect(dreamErrorText('dream_io: memory_ai: refused')).toBe(`${m.dream_error_generic({ detail: 'dream_io' })} (${m.dream_memory_ai_refused()})`);
  // O que um servidor anterior gravou, já em frase, aparece como veio.
  expect(dreamErrorText('dream_no_budget: memory_ai: resposta cortada')).toBe(`${m.dream_error_dream_no_budget()} (resposta cortada)`);
});

it('pede nova leitura só enquanto falta a contagem de um projeto ligado', () => {
  const missing = (extra: Partial<DreamProject>) => dreamUncounted({
    month: { month: '', key_usd: 0, account_usd: 0 }, running: null, suggestions: [], last_round_at: null,
    projects: [{ id: 'a', name: 'a', machines: [], new_sessions: 0, enabled: true, mode: 'key', last_dream_at: null, last_cost_usd: 0,
      last_run_id: null, last_error: null, needs_confirm: false, ...extra }],
  });
  expect(missing({ new_sessions: null })).toBe(true);
  expect(missing({ new_sessions: null, count_error: 'dream_io' })).toBe(true);
  expect(missing({ new_sessions: 3 })).toBe(false);
  expect(missing({ new_sessions: null, enabled: false })).toBe(false);
});

it('traduz o erro lançado pela API pelo código e pelo campo inválido', async () => {
  vi.spyOn(globalThis, 'fetch')
    .mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'dream_not_dreamer', msg: 'dream_not_dreamer: esta máquina não é a que sonha', params: {} } }), { status: 409 }))
    .mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'dream_invalid_config', msg: 'valor inválido', params: { field: 'hour' } } }), { status: 422 }))
    .mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'dream_invalid_config', msg: 'valor inválido', params: { field: 'project_cap_usd' } } }), { status: 422 }))
    .mockResolvedValueOnce(new Response(JSON.stringify({ detail: { code: 'dream_invalid_config', msg: 'valor inválido', params: { field: 'project_folders' } } }), { status: 422 }));
  expect(dreamFailure(await startDream(server).catch((e) => e))).toBe(m.dream_error_dream_not_dreamer());
  expect(dreamFailure(await putDreamConfig(server, { hour: '25:00' }).catch((e) => e))).toBe(m.dream_invalid_hour());
  expect(dreamFailure(await putDreamConfig(server, { project_cap_usd: 0 }).catch((e) => e))).toBe(m.dream_invalid_cap());
  expect(dreamFailure(await putDreamConfig(server, { project_folders: ['/sumiu'] }).catch((e) => e))).toBe(m.dream_folders_invalid());
  expect(dreamFailure(new Error('rede caiu'))).toBe(m.dream_error_generic({ detail: 'rede caiu' }));
});

it('classifica só os arquivos que mudaram, em ordem', () => {
  expect(dreamFileChanges({ 'a.md': '1', 'b.md': 'x', 'c.md': 'igual' }, { 'b.md': 'y', 'c.md': 'igual', 'd.md': 'novo' })).toEqual([
    { file: 'a.md', kind: 'removed' }, { file: 'b.md', kind: 'changed' }, { file: 'd.md', kind: 'added' },
  ]);
  expect(dreamFileChanges({}, {})).toEqual([]);
  // A arquivada segue gravada com outro texto; a criada e arquivada na mesma rodada é nova.
  expect(dreamFileChanges({ a: '1', b: '1' }, { a: '2', b: '2', c: '1' }, ['b', 'c'])).toEqual([
    { file: 'a', kind: 'changed' }, { file: 'b', kind: 'archived' }, { file: 'c', kind: 'added' },
  ]);
});

it('mostra até oito recusas da rodada e conta o resto', () => {
  const lines = Array.from({ length: 10 }, (_, n) => `Descartada (merge) — motivo ${n}`);
  expect(dreamDroppedText(undefined)).toBe('');
  expect(dreamDroppedText(lines.slice(0, 8)).split('\n')).toEqual(lines.slice(0, 8));
  expect(dreamDroppedText(lines).split('\n')).toEqual([...lines.slice(0, 8), m.atualizar_e_mais({ n: 2 })]);
});

it('só a rodada que gravou algo tem o que desfazer', () => {
  const base = { at: '2026-12-22T03:00:00Z', cost_usd: 0.1 };
  const refused = { ...base, project: 'memory:a', places: [], dropped: ['Descartada (merge) — motivo'] };
  const wrote = { ...base, project: 'memory:b', places: [{ machine: 'nb', root: 'memory:b', dir: null, before: {}, after: { n: 'x' }, written: true, error: null }] };
  expect(dreamOnlyDropped([refused])).toBe(true);
  expect(dreamOnlyDropped([refused, wrote])).toBe(false);
  // Servidor de antes não manda `dropped`: o Desfazer continua como estava.
  expect(dreamOnlyDropped([{ ...base, project: 'memory:c', places: [] }])).toBe(false);
});

it('sem registro nem pasta em nenhum lugar, não há Desfazer', () => {
  const project = (error: string | null) => ({ project: 'memory:a', at: '2026-12-22T03:00:00Z', cost_usd: 0,
    places: [{ machine: 'nb', root: 'memory:a', dir: null, before: {}, after: {}, written: false, error }] });
  const lost = [project('dream_record_unreadable'), project('dream_project_gone')];
  expect(dreamNothingToUndo(lost, true)).toBe(true);
  // No modo antigo a memória global ainda volta; sem saber o modo, o servidor responde.
  expect(dreamNothingToUndo(lost, false)).toBe(false);
  expect(dreamNothingToUndo(lost)).toBe(false);
  expect(dreamNothingToUndo([project('dream_project_gone')])).toBe(true);
  expect(dreamNothingToUndo([project('dream_project_gone'), project('dream_note_unreadable')], true)).toBe(false);
  expect(dreamNothingToUndo([{ ...project(null), places: [] }], true)).toBe(false);
});

it('valida horário e tetos antes de gravar', () => {
  expect(validDreamHour('03:30')).toBe(true);
  expect(validDreamHour('3:30')).toBe(false);
  expect(validDreamHour('24:00')).toBe(false);
  expect(parseDreamCap('')).toBeNull();
  expect(parseDreamCap('1,5')).toBe(1.5);
  expect(parseDreamCap('0')).toBeUndefined();
  expect(parseDreamCap('abc')).toBeUndefined();
});

it('mostra antes e depois linha a linha, mantendo as iguais', () => {
  expect(dreamLineDiff('a\nb\nc', 'a\nB\nc\nd')).toEqual([
    { kind: ' ', text: 'a' }, { kind: '-', text: 'b' }, { kind: '+', text: 'B' }, { kind: ' ', text: 'c' }, { kind: '+', text: 'd' },
  ]);
  expect(dreamLineDiff('', 'novo')).toEqual([{ kind: '+', text: 'novo' }]);
  expect(dreamLineDiff('velho', '')).toEqual([{ kind: '-', text: 'velho' }]);
});

it('deixa de fora a contagem de conversas desconhecida', () => {
  expect(dreamFactsText('vps', 3)).toBe(`vps · ${m.dream_new_sessions({ n: 3 })}`);
  expect(dreamFactsText('vps', null)).toBe('vps');
  expect(dreamFactsText('', 0)).toBe(m.dream_new_sessions({ n: 0 }));
});

it('diz o motivo de cada lugar que o desfazer não restaurou', () => {
  const label = (machine: string) => machine.toUpperCase();
  expect(dreamUndoFailures([
    { project: 'git:x', machine: 'vps', root: '/a', ok: true, error: null },
    { project: 'git:x', machine: 'nb', root: '/b', ok: false, error: 'dream_memory_changed: nb' },
    { project: 'user-memory', machine: 'vps', root: '/c', ok: false, error: null },
  ], label)).toEqual([`NB: ${m.dream_error_dream_memory_changed({ detail: 'nb' })}`, m.dream_undo_failed({ machine: 'VPS' })]);
});

describe('máquina que sonha', () => {
  /** A máquina `id` que respondeu apontando para `machine`; a primeira da lista faz de ativa. */
  const says = (id: string, machine: string, enabled = true, projectsOn?: number): DreamMachine =>
    ({ id, label: id, config: { this_machine: id, machine, enabled } as DreamConfig, projectsOn });
  const silent = (id: string, error?: string): DreamMachine => ({ id, label: id.toUpperCase(), machineId: id, error });
  const found = (id: string) => ({ kind: 'found', id });

  it('é achada mesmo quando a ativa não sabe qual é ou guarda um valor velho', () => {
    expect(pickDreamer([says('win', ''), says('note', 'note'), says('vps', 'note')])).toEqual(found('note'));
    expect(pickDreamer([says('win', 'vps'), says('note', 'note'), says('vps', 'note')])).toEqual(found('note'));
  });

  it('a ativa que ainda aponta para si perde para a que as outras apontam', () => {
    expect(pickDreamer([says('win', 'win'), says('note', 'note'), says('vps', 'note', false)])).toEqual(found('note'));
  });

  it('espera enquanto uma resposta ainda pode mudar a escolha', () => {
    expect(pickDreamer([says('win', 'win'), silent('note'), silent('vps')])).toEqual({ kind: 'waiting' });
    expect(pickDreamer([says('win', 'note'), says('note', 'note'), silent('vps')])).toEqual(found('note'));
  });

  it('fora do ar, diz qual é em vez de trocar pela ativa', () => {
    const missing = (machine: string | null) => ({ kind: 'missing', machine });
    const machines = [says('win', 'win'), says('vps', 'note'), says('pc', 'note'), silent('note', 'fora')];
    expect(pickDreamer(machines)).toEqual(missing('note'));
    expect(dreamerMissingText('note', machines)).toBe(m.dream_machine_missing({ machine: 'NOTE', error: 'fora' }));
    expect(pickDreamer([says('win', ''), silent('note', 'fora')])).toEqual(missing(null));
    expect(dreamerMissingText(null, [says('win', ''), silent('note', 'fora')])).toBe(m.dream_machine_unknown({ error: 'NOTE: fora' }));
    expect(pickDreamer([says('win', 'old')])).toEqual(missing('old'));
    expect(dreamerMissingText('old', [says('win', 'old')])).toBe(m.dream_machine_not_here({ machine: 'old' }));
    expect(pickDreamer([says('win', '')])).toEqual({ kind: 'unset' });
  });

  it('duas apontando para si: a ligada, depois a com mais projetos, depois a ordem do id', () => {
    expect(pickDreamer([says('win', 'win', false), says('note', 'note')])).toEqual(found('note'));
    expect(pickDreamer([says('win', 'win'), says('note', 'note')])).toEqual({ kind: 'tied', ids: ['win', 'note'] });
    expect(pickDreamer([says('win', 'win', true, 0), says('note', 'note', true, 31)])).toEqual(found('note'));
    expect(pickDreamer([says('win', 'win', true, 2), says('note', 'note', true, 2)])).toEqual(found('note'));
  });

  /** Caiu na última leitura; a configuração é a de antes. */
  const fell = (x: DreamMachine): DreamMachine => ({ ...x, error: 'fora' });
  const rereading = (x: DreamMachine): DreamMachine => ({ ...x, pending: true });
  const missing = (machine: string | null) => ({ kind: 'missing', machine });

  it('o que a máquina que caiu dizia antes não vale como resposta', () => {
    expect(pickDreamer([says('a', 'b'), says('w', 'b'), fell(says('b', 'a'))])).toEqual(missing('b'));
    expect(pickDreamer([says('w', 'w'), fell(says('n', 'n'))])).toEqual(found('w'));
    expect(pickDreamer([fell(says('n', 'n')), says('w', 'w', false), fell(says('v', 'n'))])).toEqual(found('w'));
    expect(pickDreamer([says('w', ''), fell(says('n', 'n'))])).toEqual(missing('n'));
    expect(pickDreamer([says('w', ''), fell(says('n', ''))])).toEqual(missing(null));
  });

  it('sendo relida, espera em vez de dar por não escolhida; a que caiu não segura ninguém', () => {
    expect(pickDreamer([says('w', ''), rereading(says('n', ''))])).toEqual({ kind: 'waiting' });
    expect(pickDreamer([says('w', 'w'), rereading(says('n', 'n'))])).toEqual({ kind: 'waiting' });
    expect(pickDreamer([says('w', 'n'), rereading(fell(says('n', 'n')))])).toEqual(missing('n'));
  });

  it('depois de uma queda, a primeira resposta não troca a que valia', () => {
    const back = [says('w', 'w'), rereading(fell(says('n', 'n'))), rereading(fell(says('b', 'n')))];
    expect(pickDreamer(back, 'n')).toEqual({ kind: 'waiting' });
    expect(pickDreamer(back, 'w')).toEqual(found('w'));
    expect(pickDreamer([says('w', 'w'), says('b', 'w'), rereading(fell(says('n', 'n')))], 'n')).toEqual(found('w'));
  });

  it('depois de uma queda, a primeira resposta que aponta para outra ausente também espera', () => {
    const back = [says('w', 'v'), rereading(fell(says('n', 'n'))), rereading(fell(says('b', 'n')))];
    expect(pickDreamer(back, 'n')).toEqual({ kind: 'waiting' });
    expect(pickDreamer([says('w', ''), ...back.slice(1)], 'b')).toEqual({ kind: 'waiting' });
    expect(pickDreamer([says('w', 'v'), says('b', 'v'), rereading(fell(says('n', 'n')))], 'n')).toEqual(missing('v'));
    expect(pickDreamer([says('w', 'v'), fell(says('n', 'n')), fell(says('b', 'n'))], 'n')).toEqual(missing('v'));
  });

  it('com todas fora do ar, a que valia segue conhecida mesmo sem ter respondido nunca', () => {
    expect(pickDreamer([fell(says('w', 'n')), silent('n', 'fora')], 'n')).toEqual(missing('n'));
    expect(pickDreamer([fell(says('w', 'n')), silent('n', 'fora')])).toEqual(missing(null));
    expect(pickDreamer([fell(says('w', 'n')), silent('n', 'fora'), fell(says('b', 'b'))], 'n')).toEqual(missing('n'));
  });

  it('com todas fora do ar, a última é a que valia ou a mais apontada', () => {
    const all = [fell(says('a', 'a')), fell(says('n', 'n')), fell(says('b', 'n'))];
    expect(pickDreamer(all)).toEqual(missing('n'));
    expect(pickDreamer(all, 'a')).toEqual(missing('a'));
  });

  it('a mais apontada fora da lista falta, em vez de perder calada para uma velha', () => {
    expect(pickDreamer([says('old', 'old'), says('a', 'gone'), says('b', 'gone')])).toEqual(missing('gone'));
    expect(pickDreamer([says('old', 'old'), says('a', 'gone')])).toEqual(found('old'));
  });

  it('só diz que a máquina não está no app quando nenhuma da lista pode ser ela', () => {
    expect(dreamerMissingText('n', [{ ...fell(says('n', 'a')), label: 'Notebook' }])).toBe(m.dream_machine_missing({ machine: 'Notebook', error: 'fora' }));
    const w = says('w', 'v');
    expect(dreamerMissingText('v', [w], [{ id: 's', label: 'VPS', machineId: 'v' }])).toBe(m.dream_machine_disabled({ machine: 'VPS' }));
    expect(dreamerMissingText('v', [w], [{ id: 's', label: 'VPS' }])).toBe(m.dream_machine_missing({ machine: 'v', error: `VPS: ${m.dream_machine_off_here()}` }));
    expect(dreamerMissingText('v', [w])).toBe(m.dream_machine_not_here({ machine: 'v' }));
  });
});

it('pede as rodadas desde um instante, em segundos inteiros', async () => {
  const fetch = vi.spyOn(globalThis, 'fetch');
  fetch.mockImplementation(() => Promise.resolve(Response.json({ runs: [], month: { month: '2026-12', key_usd: 0, account_usd: 0 }, month_cap_usd: null })));
  await getDreamRuns(server, 1765900000.7);
  expect(fetch.mock.calls.at(-1)?.[0]).toBe('https://dream.test/api/dream/runs?since=1765900000');
  await getDreamRuns(server);
  expect(fetch.mock.calls.at(-1)?.[0]).toBe('https://dream.test/api/dream/runs');
});

it('diz quando é o próximo sonho: hoje antes do horário, amanhã depois dele', () => {
  const now = new Date(2026, 11, 16, 0, 30);
  expect(dreamNextText('01:00', now)).toBe(m.memory_page_next_dream_today_one({ time: '01:00' }));
  expect(dreamNextText('03:15', now)).toBe(m.memory_page_next_dream_today({ time: '03:15' }));
  expect(dreamNextText('00:30', now)).toBe(m.memory_page_next_dream_tomorrow({ time: '00:30' }));
  expect(dreamNextText('01:00', new Date(2026, 11, 16, 2, 0))).toBe(m.memory_page_next_dream_tomorrow_one({ time: '01:00' }));
  expect(dreamNextText('25:00', now)).toBe('');
});
