import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { configureApi, _resetApiEnvForTests } from './apiEnv';
import * as m from './paraglide/messages';
import { cancelMachineMove, getMachineMovePreview, machineIdOf, machineMoveBack, machineMoveBackCanForce, machineMoveCandidate, machineMoveConversationText, machineMoveLeftText, machineMoveWarnings, readMachineMovePreview,
  startMachineMove } from './machineMove';

beforeEach(() => {
  _resetApiEnvForTests();
  configureApi({ getBaseUrl: () => '', getToken: () => null, onUnauthorized() {}, origin: null, createEventSource: vi.fn() });
});
afterEach(() => { vi.restoreAllMocks(); _resetApiEnvForTests(); });

const pc = { id: 'pc-app', label: 'PC', baseUrl: 'https://pc.test', token: 't1' };
const nb = { id: 'nb-app', label: 'Notebook', baseUrl: 'https://nb.test', token: 't2', lan: { url: 'http://192.168.0.9:8765', id: 'nb' } };

function routes(table: Record<string, { status?: number; body: unknown }>) {
  return vi.spyOn(globalThis, 'fetch').mockImplementation(async (input, init) => {
    const key = `${init?.method ?? 'GET'} ${String(input)}`;
    const hit = table[key];
    return hit ? new Response(JSON.stringify(hit.body), { status: hit.status ?? 200 }) : new Response('{"detail":"Not Found"}', { status: 404 });
  });
}

it('a prévia lida sem campo nenhum não quebra e não inventa conteúdo', () => {
  expect(readMachineMovePreview({}, 'nb')).toEqual({
    machine: 'nb', ok: false, refusal: null, branch: null, local_commits: 0, changed: 0, staged: 0, untracked: 0, bytes: 0,
    conversation: { mode: null, reason: null }, route: null, cwd_there: null, clone: false, ignored_deleted: [], ignored_left: [], ignored: null,
    fresh: [], over: null, deletes: false, files_room: null, folder: null, warnings: [],
  });
});

it('a prévia completa chega como o servidor mandou; tipo errado vira o vazio do campo', () => {
  const p = readMachineMovePreview({
    machine: 'nb', ok: true, branch: 'feat/x', local_commits: 3, changed: 5, staged: 2, untracked: 2, bytes: 1_887_436,
    conversation: { mode: 'native' }, route: 'lan', cwd_there: '/h/src/x', clone: true,
    ignored_deleted: ['.env', 7], ignored_left: [{ path: 'node_modules', bytes: 420 }, { bytes: 1 }],
    warnings: [{ code: 'share_closed', detail: 'convite' }], extra: 'ignorado',
  }, 'outra');
  expect(p).toMatchObject({ machine: 'nb', ok: true, branch: 'feat/x', local_commits: 3, changed: 5, untracked: 2, clone: true, route: 'lan',
    conversation: { mode: 'native', reason: null }, ignored_deleted: ['.env'], ignored_left: [{ path: 'node_modules', bytes: 420 }],
    warnings: [{ code: 'share_closed', detail: 'convite' }] });
  expect(readMachineMovePreview({ ok: false, refusal: { code: 'merge_in_progress' } }, 'nb').refusal).toEqual({ code: 'merge_in_progress', detail: null });
  expect(readMachineMovePreview({ route: 'pombo', conversation: { mode: 'x' } }, 'nb')).toMatchObject({ route: null, conversation: { mode: null } });
});

it('o que vai junto só entra no pedido quando existe, e a recusa de uma do grupo volta com o motivo', async () => {
  const fetch = routes({ 'POST https://pc.test/api/sessions/a/move': { status: 202, body: { id: 'mv1', others: [
    { session: 'b', id: 'mv2' }, { session: 'c', refusal: { code: 'machine_move_orq', detail: 'não' } }, { id: 'sem-nome' }] } } });
  const started = await startMachineMove(pc, 'a', 'nb', { files: ['planos/'], leave: ['videos/'],
    also: [{ name: 'b', files: [], leave: ['videos/'] }, { name: 'c', files: [], leave: [] }] });
  expect(started.others).toEqual([{ session: 'b', id: 'mv2', refusal: null }, { session: 'c', id: null, refusal: { code: 'machine_move_orq', detail: 'não' } }]);
  await startMachineMove(pc, 'a', 'nb', { files: [], leave: [], also: [] });
  expect(fetch.mock.calls.map(([, init]) => JSON.parse(String(init?.body)))).toEqual([
    { machine: 'nb', files: ['planos/'], leave: ['videos/'], also: [{ name: 'b', leave: ['videos/'] }, { name: 'c' }] }, { machine: 'nb' }]);
});

it('as rotas vão à máquina da sessão com o nome e a máquina de destino codificados', async () => {
  const fetch = routes({
    'GET https://pc.test/api/sessions/a%20b/move/preview?machine=nb': { body: { ok: true, bytes: 10 } },
    'POST https://pc.test/api/sessions/a%20b/move': { status: 202, body: { id: 'mv1' } },
    'DELETE https://pc.test/api/sessions/a%20b/move': { body: {} },
    'POST https://pc.test/api/machine-moves/mv1/back': { body: {} },
  });
  expect((await getMachineMovePreview(pc, 'a b', 'nb')).bytes).toBe(10);
  expect(await startMachineMove(pc, 'a b', 'nb')).toEqual({ id: 'mv1', others: [] });
  await cancelMachineMove(pc, 'a b');
  await machineMoveBack(pc, 'mv1', true);
  const bodies = fetch.mock.calls.map(([url, init]) => [String(url), init?.body ?? null]);
  expect(bodies).toContainEqual(['https://pc.test/api/sessions/a%20b/move', JSON.stringify({ machine: 'nb' })]);
  expect(bodies).toContainEqual(['https://pc.test/api/machine-moves/mv1/back', JSON.stringify({ force: true })]);
});

it('servidor da sessão sem a rota é versão antiga; recusa com código chega com status e código', async () => {
  routes({ 'GET https://pc.test/api/sessions/s/move/preview?machine=nb': { status: 409, body: { detail: { code: 'session_machine_move_busy', msg: 'ocupada' } } } });
  await expect(getMachineMovePreview(pc, 's', 'nb')).rejects.toMatchObject({ status: 409, code: 'session_machine_move_busy' });
  routes({});
  await expect(getMachineMovePreview(pc, 's', 'nb')).rejects.toMatchObject({ status: 404, old: true });
});

it('o id da máquina vem do que o app já aprendeu e, sem ele, da própria máquina', async () => {
  const fetch = routes({ 'GET https://pc.test/api/peers/identificador': { body: { identificador: 'pc' } } });
  expect(await machineIdOf(nb)).toBe('nb');
  expect(fetch).not.toHaveBeenCalled();
  expect(await machineIdOf(pc)).toBe('pc');
  routes({});
  expect(await machineIdOf(pc)).toBeNull();
});

it('cada máquina da janela diz o estado e só a que aceita é escolhível', () => {
  const ready = readMachineMovePreview({ ok: true, clone: false }, 'nb');
  expect(machineMoveCandidate({ state: 'ready', preview: ready }, 7)).toEqual({
    text: `${m.machine_move_status_has_repo()} · ${m.machine_move_status_sessions({ n: 7 })}`, selectable: true,
  });
  expect(machineMoveCandidate({ state: 'ready', preview: { ...ready, clone: true } }, 0)).toEqual({ text: m.machine_move_status_clone(), selectable: true });
  expect(machineMoveCandidate({ state: 'offline' }, 2)).toEqual({ text: m.machine_move_status_offline(), selectable: false });
  expect(machineMoveCandidate({ state: 'loading' }, 2)).toEqual({ text: m.machine_move_status_checking(), selectable: false });
  expect(machineMoveCandidate({ state: 'failed', error: 'sem rota' }, 2)).toEqual({ text: m.machine_move_status_unread({ error: 'sem rota' }), selectable: false });
  const refused = readMachineMovePreview({ ok: false, refusal: { code: 'codigo_sem_frase_xyz', detail: 'o motivo' } }, 'nb');
  expect(machineMoveCandidate({ state: 'ready', preview: refused }, 1)).toEqual({ text: 'o motivo', selectable: false });
  const outdated = readMachineMovePreview({ ok: false, refusal: { code: 'machine_move_peer_outdated', detail: 'atualize-a' } }, 'nb');
  expect(machineMoveCandidate({ state: 'ready', preview: outdated }, 1)).toEqual({ text: m.machine_move_status_old(), selectable: false });
  const silent = readMachineMovePreview({ ok: false, refusal: { code: 'machine_move_peer_unreachable', detail: 'timeout' } }, 'nb');
  expect(machineMoveCandidate({ state: 'ready', preview: silent }, 1)).toEqual({ text: m.machine_move_status_offline(), selectable: false });
});

it('recusa com código conhecido sai na frase dele, antes do detalhe em português', () => {
  const refused = (code: string) => readMachineMovePreview({ ok: false, refusal: { code, detail: 'detalhe do servidor' } }, 'nb');
  expect(machineMoveCandidate({ state: 'ready', preview: refused('machine_move_git_branch_diverged') }, 1))
    .toEqual({ text: m.machine_move_code_git_branch_diverged(), selectable: false });
  expect(machineMoveCandidate({ state: 'ready', preview: refused('machine_move_codigo_novo') }, 1)).toEqual({ text: 'detalhe do servidor', selectable: false });
});

it('os avisos conhecidos saem no idioma do app; o de ignorados fica com as linhas dos arquivos', () => {
  const p = readMachineMovePreview({ warnings: [{ code: 'machine_move_share_closes', detail: 'pt' }, { code: 'machine_move_ignored_lost', detail: 'pt' },
    { code: 'aviso_novo', detail: 'como veio' }] }, 'nb');
  expect(machineMoveWarnings(p)).toEqual([m.machine_move_warning_share_closes(), 'como veio']);
});

it('os ignorados que não vão são contados depois dos primeiros', () => {
  const left = (n: number) => Array.from({ length: n }, (_, i) => ({ path: `f${i}`, bytes: 512 }));
  expect(machineMoveLeftText([])).toBeNull();
  expect(machineMoveLeftText(left(1))).toBe(m.machine_move_left({ files: 'f0 (512 B)' }));
  const text = machineMoveLeftText(left(300))!;
  expect(text).toContain('f3 (512 B)');
  expect(text).not.toContain('f4 ');
  expect(text).toContain('296');
  const secrets = Array.from({ length: 6 }, (_, i) => ({ path: `app${i}/.env`, bytes: 512, keep: true }));
  const withSecrets = machineMoveLeftText([...secrets, ...left(3)])!;
  for (const s of secrets) expect(withSecrets).toContain(s.path);
  expect(withSecrets).not.toContain('f0');
  // Servidor de antes da marca `keep`: vale o nome.
  const old = readMachineMovePreview({ ignored_left: Array.from({ length: 5 }, (_, i) => ({ path: `.env.${i}`, bytes: 512 })) }, 'nb');
  expect(machineMoveLeftText(old.ignored_left)).toContain('.env.4');
});

it('o motivo do resumo sai no idioma do app; motivo novo aparece como veio', () => {
  expect(machineMoveConversationText({ mode: 'native', reason: null })).toBe(m.machine_move_conversation_native());
  const whole = readMachineMovePreview({ conversation: { mode: 'native', bytes: 287 * 1024 * 1024 } }, 'nb').conversation;
  expect(machineMoveConversationText(whole)).toBe(`${m.machine_move_conversation_native()} · 287 MB`);
  expect(machineMoveConversationText({ mode: 'summary', reason: 'no_space' }))
    .toBe(`${m.machine_move_conversation_summary()} · ${m.machine_move_reason_no_space()}`);
  expect(machineMoveConversationText({ mode: 'summary', reason: 'other_path' }))
    .toBe(`${m.machine_move_conversation_summary()} · ${m.machine_move_reason_other_path()}`);
  expect(machineMoveConversationText({ mode: 'summary', reason: 'motivo_novo' })).toBe(`${m.machine_move_conversation_summary()} · motivo_novo`);
  expect(machineMoveConversationText({ mode: null, reason: null })).toBeNull();
});

it('voltar sem a confirmação de lá só é oferecido quando a recusa traz params.force', async () => {
  const back = (body: unknown) => {
    routes({ 'POST https://pc.test/api/machine-moves/mv1/back': { status: 409, body } });
    return machineMoveBack(pc, 'mv1').then(() => null, (e: unknown) => e);
  };
  expect(machineMoveBackCanForce(await back({ detail: { code: 'machine_move_peer_unreachable', msg: 'muda', params: { force: true } } }))).toBe(true);
  expect(machineMoveBackCanForce(await back({ detail: { code: 'machine_move_back_refused', msg: 'recusou' } }))).toBe(false);
  expect(machineMoveBackCanForce(new Error('PC não respondeu em 20s — servidor fora do ar?'))).toBe(false);
});
