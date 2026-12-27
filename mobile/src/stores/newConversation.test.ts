import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { parseImageMessage, splitContextRefs, type SessionInfo } from '@hangar/core';

const { memory, calls, failWrites } = vi.hoisted(() => ({
  memory: new Map<string, string>(),
  failWrites: { on: false, drafts: false, remove: false },
  calls: {
    create: vi.fn(),
    sessions: vi.fn(),
    progress: vi.fn(),
    send: vi.fn(),
    history: vi.fn(),
    upload: vi.fn(),
    media: vi.fn(),
  },
}));

vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({
    getString: (key: string) => memory.get(key),
    set: (key: string, value: string) => {
      if (failWrites.on || (failWrites.drafts && key.startsWith('draft.v1:'))) throw new Error('disk full');
      memory.set(key, value);
    },
    remove: (key: string) => {
      if (failWrites.remove) throw new Error('disk unavailable');
      memory.delete(key);
    },
    getAllKeys: () => [...memory.keys()],
  }),
}));
vi.mock('expo-secure-store', () => ({
  getItemAsync: async () => null,
  setItemAsync: async () => {},
  deleteItemAsync: async () => {},
}));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  createSessionForServer: calls.create,
  fetchSessionsForServer: calls.sessions,
  getCreationProgress: calls.progress,
  sendInputForServer: calls.send,
  getHistory: calls.history,
  uploadFromDiskForServer: calls.upload,
  waitUploadMediaForServer: calls.media,
}));
vi.mock('../net/uploadFromDisk', () => ({ sendFromDisk: (uri: string) => ({ fromDisk: uri }), diskFileSize: async () => 4096 }));

import { contextRefsKey, contextRefsSnapshot, useContextRefs, type DraftContextRef } from './contextRefs';
import { useServers } from './servers';
import { readDraft, readRecoverableDraft, recoverHeldAudios, writeDraft } from './drafts';
import { dictationAttachment, savePending, setDictationBusy, usePendingDictations, waitingDictations } from './pendingDictations';
import * as m from '@hangar/core/src/paraglide/messages';
import {
  _resetNewConversationForTests, abandonUnknownAttempt, adoptCandidate, beginAttempt, discardAttempt, recoverAttempt,
  restoreAttempt, restoreAttempts, useNewConversation, sendFirstInput, readFirstInput, confirmFirstInput, autoSessionName, recordingsInCreation,
} from './newConversation';

const serverA = { id: 'server-a', label: 'A', baseUrl: 'http://a', token: 'secret-a' };
const serverB = { id: 'server-b', label: 'B', baseUrl: 'http://b', token: 'secret-b' };
const input = { body: { cwd: '/repo/mobile', provider: 'codex' as const }, text: 'oi' };

async function settle() {
  for (let i = 0; i < 20; i++) await Promise.resolve();
}

const httpError = (status: number, message = `${status}: detalhe`) => Object.assign(new Error(message), { status });
const attempt = (serverId = 'server-a') => useNewConversation.getState().attempts[serverId];
const issue = (serverId = 'server-a') => useNewConversation.getState().issues[serverId];
const stored = (serverId = 'server-a') => JSON.parse(memory.get(`create.attempt.v1:${serverId}`)!);

describe('newConversation', () => {
  beforeEach(() => {
    memory.clear();
    failWrites.on = false;
    failWrites.drafts = false;
    failWrites.remove = false;
    vi.clearAllMocks();
    _resetNewConversationForTests();
    useServers.setState({ servers: [serverA, serverB], activeId: 'server-b' });
    calls.sessions.mockResolvedValue([]);
    calls.progress.mockResolvedValue({ step: null, params: {} });
  });
  beforeEach(() => { vi.stubGlobal('fetch', vi.fn(async () => new Response(null))); });
  afterEach(() => { vi.unstubAllGlobals(); });

  it('criação publica sessão somente depois de gravar texto na chave real; recuperação termina handoff interrompido', async () => {
    calls.create.mockImplementation(async (_server, body) => {
      failWrites.drafts = true;
      return { name: body.name, state: 'idle', jsonl: '/transcript/first' };
    });
    await beginAttempt('server-a', input);
    expect(issue()?.kind).toBe('local');
    expect(attempt()?.sessionName).toBeNull();
    expect(stored().phase).toBe('created');
    const name = stored().sessionName;
    failWrites.drafts = false;
    _resetNewConversationForTests();
    expect(restoreAttempt('server-a')?.phase).toBe('created');
    expect(readDraft('server-a', name)).toMatchObject({ text: 'oi', submission: null });
    await beginAttempt('server-a', input);
    expect(calls.create).toHaveBeenCalledOnce();
  });

  it('persiste body, destino, nome e texto antes do POST e nunca grava token', async () => {
    const create = Promise.withResolvers<SessionInfo>();
    calls.create.mockReturnValue(create.promise);
    void beginAttempt('server-a', input);
    await settle();

    expect(calls.create).toHaveBeenCalledOnce();
    const saved = stored();
    expect(saved).toMatchObject({ serverId: 'server-a', text: 'oi', phase: 'creating', sessionName: null });
    expect(saved.body).toMatchObject({ cwd: '/repo/mobile', provider: 'codex' });
    expect(saved.body.name).toBe('mobile');
    expect(calls.create.mock.calls[0][0]).toBe(serverA);
    expect(calls.create.mock.calls[0][1]).toEqual(saved.body);
    expect(JSON.stringify([...memory.values()])).not.toContain('secret');
  });

  it('"Abrir na <máquina>": o pedido vai ao servidor daqui com a máquina da regra; tentativa, envio e recuperação são de lá', async () => {
    calls.create.mockImplementation(async (_server, body) => ({ name: body.name, state: 'idle' }));
    calls.send.mockResolvedValue(undefined);
    await beginAttempt('server-a', {
      body: { cwd: '/repo/mobile', provider: 'claude', config_dir: '/h/.claude-x', prewarm: 'r1' }, reserveName: 'mobile',
      text: 'oi', forward: { via: 'server-b', machine: 'vm' },
    });
    expect(calls.create).toHaveBeenCalledOnce();
    const [asked, body] = calls.create.mock.calls[0];
    expect(asked).toBe(serverB);
    expect(body).toMatchObject({ cwd: '/repo/mobile', provider: 'claude', name: 'mobile', machine: 'vm' });
    expect(body).not.toHaveProperty('config_dir');
    expect(body).not.toHaveProperty('prewarm');
    // O nome livre é conferido na máquina da regra, onde a sessão nasce.
    expect(calls.sessions).toHaveBeenCalledWith(serverA);
    expect(attempt('server-b')).toBeUndefined();
    expect(stored()).toMatchObject({ serverId: 'server-a', phase: 'created', sessionName: 'mobile' });
    await sendFirstInput('server-a', attempt()!.id);
    expect(calls.send).toHaveBeenCalledWith(serverA, 'mobile', 'oi');
  });

  it('encaminhada e incerta, a recuperação aceita a sessão lá numa pasta traduzida', async () => {
    calls.create.mockRejectedValue(httpError(503));
    await beginAttempt('server-a', { body: { cwd: '/repo/mobile', provider: 'claude' }, text: 'oi', forward: { via: 'server-b', machine: 'vm' } });
    expect(attempt()?.phase).toBe('create_unknown');
    calls.sessions.mockResolvedValue([{ name: 'mobile', cwd: '/home/vm/repo/mobile', provider: 'claude' }]);
    await recoverAttempt('server-a');
    expect(calls.sessions).toHaveBeenLastCalledWith(serverA);
    expect(issue()?.kind).toBe('candidate');
  });

  it('dois toques e remontagem durante a criação disparam um único POST', async () => {
    const create = Promise.withResolvers<SessionInfo>();
    calls.create.mockReturnValue(create.promise);
    const first = beginAttempt('server-a', input);
    const second = beginAttempt('server-a', { ...input, text: 'outro' });
    await settle();
    expect(restoreAttempt('server-a')?.phase).toBe('creating');
    void beginAttempt('server-a', input);
    await settle();
    expect(calls.create).toHaveBeenCalledOnce();

    create.resolve({ name: stored().body.name, state: 'idle' } as SessionInfo);
    await Promise.all([first, second]);
    expect(attempt()).toMatchObject({ phase: 'created', text: 'oi' });
    await beginAttempt('server-a', input);
    expect(calls.create).toHaveBeenCalledOnce();
  });

  it('evita nome já visível na lista sem depender dela para arbitrar', async () => {
    calls.create.mockImplementation(async (_s, body) => ({ name: body.name, state: 'idle' }));
    calls.sessions.mockResolvedValue([{ name: 'mobile', state: 'idle' }, { name: 'mobile-2', state: 'idle' }]);
    await beginAttempt('server-a', input);
    expect(attempt()?.sessionName).toBe('mobile-3');

    _resetNewConversationForTests(); memory.clear();
    calls.sessions.mockRejectedValue(new Error('offline'));
    await beginAttempt('server-a', input);
    expect(calls.create).toHaveBeenCalledTimes(2);
  });

  it('nome automático segue a regra das outras telas: acento vira letra sem acento', async () => {
    calls.create.mockImplementation(async (_s, body) => ({ name: body.name, state: 'idle' }));
    await beginAttempt('server-a', { ...input, body: { ...input.body, cwd: '/home/x/Área de trabalho' } });
    expect(calls.create.mock.calls[0][1].name).toBe('Area-de-trabalho');
  });

  it('processo reaberto converte creating em create_unknown e não repete o POST', async () => {
    calls.create.mockReturnValue(new Promise(() => {}));
    void beginAttempt('server-a', input);
    await settle();
    const id = stored().id;
    _resetNewConversationForTests();

    await beginAttempt('server-a', input);
    expect(attempt()?.phase).toBe('create_unknown');
    expect(stored()).toMatchObject({ id, phase: 'create_unknown' });
    expect(issue()?.kind).toBe('unknown');
    expect(calls.create).toHaveBeenCalledOnce();
  });

  it('processo reaberto converte sending em send_unknown', () => {
    memory.set('create.attempt.v1:server-a', JSON.stringify({
      id: 'attempt-1', serverId: 'server-a', text: 'oi', phase: 'sending', sessionName: 'repo-mobile',
      body: { name: 'repo-mobile', cwd: '/repo' },
    }));
    expect(restoreAttempt('server-a')).toMatchObject({ phase: 'send_unknown', sessionName: 'repo-mobile', text: 'oi' });
  });

  it.each([
    ['timeout', new Error('A não respondeu em 8s — servidor fora do ar?')],
    ['rede', new TypeError('Network request failed')],
    ['5xx', httpError(502)],
    ['408', httpError(408)],
  ])('create sem resultado conclusivo (%s) fica incerto e não cria outra sessão', async (_label, cause) => {
    calls.create.mockRejectedValue(cause);
    await beginAttempt('server-a', input);
    expect(attempt()?.phase).toBe('create_unknown');
    expect(issue()?.kind).toBe('unknown');
    await beginAttempt('server-a', { ...input, text: 'de novo' });
    expect(calls.create).toHaveBeenCalledOnce();
    expect(attempt()?.text).toBe('oi');
  });

  it('409 mostra a causa e não ganha novo sufixo automaticamente', async () => {
    calls.create.mockRejectedValue(httpError(409, '409: modo de permissao so vale para claude'));
    await beginAttempt('server-a', input);
    const name = attempt()!.body.name;
    expect(attempt()?.phase).toBe('create_unknown');
    expect(issue()).toEqual({ kind: 'conflict', message: '409: modo de permissao so vale para claude' });
    await beginAttempt('server-a', input);
    expect(calls.create).toHaveBeenCalledOnce();
    expect(attempt()?.body.name).toBe(name);
  });

  it('409 erro_nome_em_uso é recusa definitiva: volta ao rascunho e nunca recupera a sessão antiga pelo nome', async () => {
    calls.create.mockRejectedValue(Object.assign(httpError(409, 'já existe uma sessão com esse nome'), { code: 'erro_nome_em_uso' }));
    await beginAttempt('server-a', input);
    expect(attempt()).toMatchObject({ phase: 'draft', text: 'oi' });
    expect(issue()).toEqual({ kind: 'rejected', message: 'já existe uma sessão com esse nome' });

    const name = attempt()!.body.name;
    calls.sessions.mockResolvedValue([{ name, cwd: '/repo/mobile', provider: 'codex', state: 'idle' }]);
    await recoverAttempt('server-a');
    expect(issue()?.kind).toBe('rejected');
    expect(adoptCandidate('server-a', attempt()!.id)).toBe(false);
  });

  it('o nome automático das outras telas pula a lista e os recusados, e diz se a lista respondeu', async () => {
    calls.sessions.mockResolvedValue([{ name: 'mobile', state: 'idle' }]);
    expect(await autoSessionName(serverA, '/repo/mobile', ['mobile-2'])).toEqual({ name: 'mobile-3', known: true });
    calls.sessions.mockRejectedValue(new Error('offline'));
    expect(await autoSessionName(serverA, '/repo/mobile')).toEqual({ name: 'mobile', known: false });
  });

  it('nome automático em uso tenta uma vez com o próximo, mesmo sem a lista', async () => {
    calls.sessions.mockRejectedValue(new Error('503'));
    calls.create.mockImplementation(async (_s, body) => ({ name: body.name, state: 'idle' }));
    calls.create.mockRejectedValueOnce(Object.assign(httpError(409, 'já existe uma sessão com esse nome'), { code: 'erro_nome_em_uso' }));
    await beginAttempt('server-a', input);
    expect(calls.create.mock.calls.map((c) => c[1].name)).toEqual(['mobile', 'mobile-2']);
    expect(attempt()?.sessionName).toBe('mobile-2');
    expect(issue()).toBeNull();
  });

  it('a reserva só vai com o nome dela: a repetição por nome em uso e o nome digitado saem sem ela', async () => {
    calls.sessions.mockRejectedValue(new Error('503'));
    calls.create.mockImplementation(async (_s, body) => ({ name: body.name, state: 'idle' }));
    calls.create.mockRejectedValueOnce(Object.assign(httpError(409, 'já existe uma sessão com esse nome'), { code: 'erro_nome_em_uso' }));
    const reserved = { ...input, body: { ...input.body, prewarm: 'k1' }, reserveName: 'reserva' };
    await beginAttempt('server-a', reserved);
    expect(calls.create.mock.calls.map((c) => [c[1].name, c[1].prewarm])).toEqual([['reserva', 'k1'], ['mobile', undefined]]);

    _resetNewConversationForTests();
    memory.clear();
    calls.create.mockClear();
    await beginAttempt('server-a', { ...reserved, body: { ...reserved.body, name: 'meu-nome' } });
    expect(calls.create.mock.calls[0][1]).toMatchObject({ name: 'meu-nome' });
    expect(calls.create.mock.calls[0][1]).not.toHaveProperty('prewarm');
  });

  it('nome explícito é gravado antes do POST e não ganha sufixo nem troca após conflito', async () => {
    const create = Promise.withResolvers<SessionInfo>();
    calls.create.mockReturnValue(create.promise);
    calls.sessions.mockResolvedValue([{ name: 'meu-nome', state: 'idle' }]);
    void beginAttempt('server-a', { ...input, body: { ...input.body, name: ' meu-nome ' } });
    await settle();
    expect(stored().body.name).toBe('meu-nome');
    expect(calls.create.mock.calls[0][1]).toEqual(stored().body);

    create.reject(httpError(409, '409: nome em uso'));
    await settle();
    expect(attempt()).toMatchObject({ phase: 'create_unknown', body: { name: 'meu-nome' } });
    expect(restoreAttempt('server-a')?.body.name).toBe('meu-nome');
    await beginAttempt('server-a', { ...input, body: { ...input.body, name: 'outro' } });
    expect(calls.create).toHaveBeenCalledOnce();
  });

  it('branch nova sem nome segue o nome final da sessão; com nome digitado, fica o digitado', async () => {
    calls.create.mockImplementation(async (_s, body) => ({ name: body.name, state: 'idle' }));
    const worktree = { new_branch: true, base: 'main' };
    await beginAttempt('server-a', { ...input, body: { ...input.body, ...worktree, branch: '' } });
    const sent = calls.create.mock.calls[0][1];
    expect(sent.name).toBe('mobile');
    expect(sent).toMatchObject({ branch: sent.name, new_branch: true, base: 'main' });

    _resetNewConversationForTests(); memory.clear();
    await beginAttempt('server-a', { ...input, body: { ...input.body, ...worktree, branch: 'feat-x', name: 'meu-nome' } });
    expect(calls.create.mock.calls[1][1]).toMatchObject({ name: 'meu-nome', branch: 'feat-x', new_branch: true });
  });

  it('branch nova sem nome segue o nome digitado da sessão já limpo', async () => {
    calls.create.mockImplementation(async (_s, body) => ({ name: body.name, state: 'idle' }));
    await beginAttempt('server-a', { ...input, body: { ...input.body, new_branch: true, branch: '', name: 'Minha Sessão' } });
    expect(calls.create.mock.calls[0][1]).toMatchObject({ name: 'Minha Sessão', branch: 'Minha-Sessao', new_branch: true });
  });

  it('recusa definitiva (cwd inválido) volta ao rascunho editável com o motivo do servidor', async () => {
    calls.create.mockRejectedValueOnce(httpError(400, '400: diretório não existe'));
    await beginAttempt('server-a', input);
    expect(attempt()).toMatchObject({ phase: 'draft', text: 'oi' });
    expect(issue()).toEqual({ kind: 'rejected', message: '400: diretório não existe' });

    calls.create.mockImplementation(async (_s, body) => ({ name: body.name, state: 'idle' }));
    await beginAttempt('server-a', { ...input, body: { ...input.body, cwd: '/repo/outro' } });
    expect(attempt()).toMatchObject({ phase: 'created' });
    expect(attempt()?.body.cwd).toBe('/repo/outro');
    expect(calls.create).toHaveBeenCalledTimes(2);
  });

  it('GET vazio não prova falha: recuperação só consulta e mantém a incerteza', async () => {
    calls.create.mockRejectedValue(httpError(503));
    await beginAttempt('server-a', input);
    calls.sessions.mockClear();

    await recoverAttempt('server-a');
    expect(calls.sessions).toHaveBeenCalledWith(serverA);
    expect(calls.progress).toHaveBeenCalledWith(attempt()!.body.name, serverA);
    expect(attempt()?.phase).toBe('create_unknown');
    expect(issue()?.kind).toBe('not_found');

    calls.progress.mockResolvedValue({ step: 'spawn', params: {} });
    await recoverAttempt('server-a');
    expect(issue()?.kind).toBe('in_progress');

    calls.sessions.mockRejectedValue(new Error('offline'));
    await recoverAttempt('server-a');
    expect(issue()?.kind).toBe('recover_failed');
    expect(calls.create).toHaveBeenCalledOnce();
  });

  it('candidata compatível só vira criada por ação explícita; incompatível é conflito', async () => {
    calls.create.mockRejectedValue(httpError(504));
    await beginAttempt('server-a', input);
    const name = attempt()!.body.name;

    calls.sessions.mockResolvedValue([{ name, cwd: '/outro', provider: 'codex', state: 'idle' }]);
    await recoverAttempt('server-a');
    expect(issue()?.kind).toBe('conflict');
    expect(adoptCandidate('server-a', attempt()!.id)).toBe(false);

    calls.sessions.mockResolvedValue([{ name, cwd: '/repo/mobile', provider: 'codex', state: 'idle' }]);
    await recoverAttempt('server-a');
    expect(issue()?.kind).toBe('candidate');
    expect(attempt()?.phase).toBe('create_unknown');
    expect(adoptCandidate('server-a', 'outra-tentativa')).toBe(false);
    expect(adoptCandidate('server-a', attempt()!.id)).toBe(true);
    expect(attempt()).toMatchObject({ phase: 'created', sessionName: name });
    expect(stored().phase).toBe('created');
  });

  it('destino fica congelado no servidor capturado; troca de máquina não recebe o resultado', async () => {
    const create = Promise.withResolvers<SessionInfo>();
    calls.create.mockReturnValue(create.promise);
    void beginAttempt('server-a', input);
    await settle();
    useServers.setState({ activeId: 'server-a' });
    useServers.setState({ activeId: 'server-b' });
    create.resolve({ name: stored().body.name, state: 'idle' } as SessionInfo);
    await settle();

    expect(attempt('server-a')?.phase).toBe('created');
    expect(attempt('server-b')).toBeUndefined();
    expect(memory.has('create.attempt.v1:server-b')).toBe(false);
  });

  it('resultado antigo não pisa na tentativa nova depois de descartar', async () => {
    calls.create.mockRejectedValueOnce(httpError(500));
    await beginAttempt('server-a', input);
    const old = attempt()!;
    discardAttempt('server-a', old.id);
    expect(memory.has('create.attempt.v1:server-a')).toBe(false);

    const create = Promise.withResolvers<SessionInfo>();
    calls.create.mockReturnValue(create.promise);
    void beginAttempt('server-a', { ...input, text: 'nova' });
    await settle();
    expect(adoptCandidate('server-a', old.id)).toBe(false);
    create.resolve({ name: stored().body.name, state: 'idle' } as SessionInfo);
    await settle();
    expect(attempt()).toMatchObject({ phase: 'created', text: 'nova' });
  });

  it('falha ao gravar no aparelho não dispara POST nem publica tentativa', async () => {
    failWrites.on = true;
    await beginAttempt('server-a', input);
    expect(calls.create).not.toHaveBeenCalled();
    expect(attempt()).toBeUndefined();
    expect(issue()?.kind).toBe('local');
  });

  it('tentativa gravada inválida é descartada com aviso', () => {
    memory.set('create.attempt.v1:server-a', '{"token":"secret"');
    expect(restoreAttempt('server-a')).toBeNull();
    expect(issue()?.kind).toBe('local');
    expect(issue()?.message).not.toContain('secret');
    expect(memory.has('create.attempt.v1:server-a')).toBe(false);
  });
});

// Sem ACK não há limpeza; falha de input nunca inicia outra criação.
describe('primeiro input', () => {
  beforeEach(() => {
    memory.clear(); failWrites.on = false; failWrites.drafts = false; failWrites.remove = false; vi.clearAllMocks();
    _resetNewConversationForTests();
    useServers.setState({ servers: [serverA, serverB], activeId: 'server-a' });
    calls.sessions.mockResolvedValue([]);
    calls.create.mockImplementation(async (_server, body) => ({ name: body.name, state: 'idle' }));
    calls.send.mockResolvedValue(undefined);
    calls.history.mockResolvedValue([]);
    vi.stubGlobal('fetch', vi.fn(async () => new Response(null)));
  });
  afterEach(() => { vi.unstubAllGlobals(); });

  it('anexo escolhido antes da sessão sobe direto do arquivo no disco e a primeira mensagem leva o caminho', async () => {
    calls.upload.mockResolvedValue({ path: '/up/pacote.zip' });
    const attachment = { uri: 'file:///docs/draft-attachments/1-1.zip', name: 'pacote.zip', mime: 'application/zip', kind: 'file' as const };
    await beginAttempt('server-a', { ...input, attachments: [attachment] });
    const created = attempt()!;
    await sendFirstInput('server-a', created.id);
    expect(calls.upload).toHaveBeenCalledExactlyOnceWith(serverA, created.sessionName,
      { name: 'pacote.zip', type: 'application/zip', size: 4096 }, { fromDisk: 'file:///docs/draft-attachments/1-1.zip' });
    expect(calls.send).toHaveBeenCalledExactlyOnceWith(serverA, created.sessionName, expect.stringContaining('/up/pacote.zip'));
    expect(calls.media).not.toHaveBeenCalled();
  });

  describe('ditado que está no texto', () => {
    const spoken = { id: 'd1', screen: 'create' as const, serverId: 'server-a', uri: 'file:///docs/draft-attachments/1-1.wav', name: 'ditado.wav',
      mime: 'audio/wav', durationMs: 3000, delivered: true };
    const dictated = { spans: { text: 'oi', list: [{ id: 'd1', start: 0, end: 2, typed: [], joined: false }] },
      dictations: [{ id: 'd1', number: 1, durationMs: 3000, raw: 'oi', applied: 'cru', versions: { cru: 'oi' } }],
      recordings: [{ id: 'd1' }] };
    const inDraft = { ...dictated, recordings: [{ id: 'd1', uri: spoken.uri }] };
    const kept = () => usePendingDictations.getState().items.map((x) => x.id);
    beforeEach(() => {
      savePending([spoken]);
      calls.create.mockReset().mockImplementation(async (_s, body) => ({ name: body.name, state: 'idle' }));
      calls.send.mockReset().mockResolvedValue(undefined);
    });

    it('a mensagem vai só com o texto, e o áudio passa ao rascunho da sessão até ela chegar', async () => {
      await beginAttempt('server-a', { ...input, dictated });
      const name = attempt()!.sessionName!;
      expect(kept()).toEqual([]);
      expect(readDraft('server-a', name)).toMatchObject({ text: 'oi', attachments: [], ...inDraft });
      await sendFirstInput('server-a', attempt()!.id);
      expect(calls.send.mock.calls[0][2]).toBe('oi');
      expect(readDraft('server-a', name)).toMatchObject({ text: '', recordings: [] });
    });

    it('envio que falha devolve texto, trecho e áudio ao rascunho da sessão', async () => {
      calls.send.mockRejectedValueOnce(httpError(422));
      await beginAttempt('server-a', { ...input, dictated });
      await sendFirstInput('server-a', attempt()!.id);
      expect(readDraft('server-a', attempt()!.sessionName!)).toMatchObject({ text: 'oi', ...inDraft });
    });

    it('app encerrado com a mensagem a caminho: o áudio continua no disco e volta ao abrir a conversa', async () => {
      const ack = Promise.withResolvers<void>();
      calls.send.mockReturnValueOnce(ack.promise);
      await beginAttempt('server-a', { ...input, dictated });
      const name = attempt()!.sessionName!;
      const sending = sendFirstInput('server-a', attempt()!.id);
      await settle();
      const atKill = memory.get(`draft.v1:server-a::${name}`)!;
      expect(readDraft('server-a', name)?.recordings).toEqual([]);
      ack.resolve();
      await sending;
      memory.set(`draft.v1:server-a::${name}`, atKill);
      recoverHeldAudios('server-a', name);
      expect(readDraft('server-a', name)).toMatchObject({ recordings: inDraft.recordings, dictations: inDraft.dictations, submission: { status: 'unknown', recordingIds: ['d1'] } });
      expect(readDraft('server-a', name)?.submission?.held).toBeUndefined();
    });

    it('criação recusada ou incerta não tira o áudio do campo', async () => {
      calls.create.mockRejectedValueOnce(httpError(422)).mockRejectedValueOnce(httpError(500));
      await beginAttempt('server-a', { ...input, dictated });
      expect(kept()).toEqual(['d1']);
      expect([...recordingsInCreation(useNewConversation.getState().attempts)]).toEqual([]);
      await beginAttempt('server-a', { ...input, dictated });
      expect(kept()).toEqual(['d1']);
      expect([...recordingsInCreation(useNewConversation.getState().attempts)]).toEqual(['d1']);
    });

    it('áudio tirado do campo com a criação incerta não volta no rascunho da sessão', async () => {
      const create = Promise.withResolvers<SessionInfo>();
      calls.create.mockReturnValueOnce(create.promise);
      const sending = beginAttempt('server-a', { ...input, dictated });
      await settle();
      savePending([]);
      create.resolve({ name: attempt()!.body.name, state: 'idle' } as SessionInfo);
      await sending;
      expect(readDraft('server-a', attempt()!.sessionName!)?.recordings).toBeUndefined();
    });
  });

  describe('fala que não virou texto', () => {
    const voice = { id: 'v1', screen: 'create' as const, serverId: 'server-a', uri: 'file:///docs/draft-attachments/1-1.m4a', name: 'ditado.m4a',
      mime: 'audio/m4a', durationMs: 134_000 };
    const attachment = dictationAttachment(voice);
    const waiting = () => waitingDictations(usePendingDictations.getState(), 'create').map((x) => x.id);
    beforeEach(() => { savePending([voice]); setDictationBusy([voice.id], false); });

    it('vai sozinha para a sessão nova, com o pedido de transcrição, e a sessão passa a ser dona do arquivo', async () => {
      calls.upload.mockResolvedValue({ path: '/up/1-a.m4a' });
      await beginAttempt('server-a', { ...input, text: '', attachments: [attachment] });
      expect(usePendingDictations.getState().items).toEqual([]);
      expect(readDraft('server-a', attempt()!.sessionName!)?.attachments).toEqual([attachment]);
      await sendFirstInput('server-a', attempt()!.id);
      const sent = calls.send.mock.calls[0][2] as string;
      expect(sent).toBe(`📎 ${m.board_arquivo()}: /up/1-a.m4a ${m.dictation_audio_request_time({ time: '2:14' })}`);
      // A conversa mostra o arquivo, sem a frase como legenda.
      expect(parseImageMessage(sent)).toMatchObject({ caption: '', files: ['1-a.m4a'] });
      expect(attempt()?.phase).toBe('sent');
    });

    it('envio que falha deixa o áudio no rascunho da sessão', async () => {
      calls.upload.mockRejectedValue(new Error('offline'));
      await beginAttempt('server-a', { ...input, attachments: [attachment] });
      await sendFirstInput('server-a', attempt()!.id);
      expect(calls.send).not.toHaveBeenCalled();
      expect(readDraft('server-a', attempt()!.sessionName!)?.attachments).toEqual([attachment]);
    });

    it('presa enquanto a criação corre; recusada, volta a esperar na tela', async () => {
      const create = Promise.withResolvers<SessionInfo>();
      calls.create.mockReturnValue(create.promise);
      const sending = beginAttempt('server-a', { ...input, attachments: [attachment] });
      await settle();
      expect(waiting()).toEqual([]);
      create.reject(httpError(422));
      await sending;
      expect(waiting()).toEqual(['v1']);
    });

    it('com a criação incerta segue presa até a pessoa descartar a tentativa', async () => {
      calls.create.mockRejectedValue(httpError(500));
      await beginAttempt('server-a', { ...input, attachments: [attachment] });
      expect(attempt()?.phase).toBe('create_unknown');
      expect(waiting()).toEqual([]);
      discardAttempt('server-a', attempt()!.id);
      expect(waiting()).toEqual(['v1']);
    });

    it('outra máquina criando com o mesmo áudio segura a reserva quando a recusada é relida ou descartada', async () => {
      calls.create.mockRejectedValueOnce(httpError(422)).mockRejectedValueOnce(httpError(500));
      await beginAttempt('server-a', { ...input, attachments: [attachment] });
      await beginAttempt('server-b', { ...input, attachments: [attachment] });
      const refused = attempt()!;
      expect(refused.phase).toBe('draft');
      restoreAttempt('server-a');
      expect(waiting()).toEqual([]);
      discardAttempt('server-a', refused.id);
      expect(waiting()).toEqual([]);
    });

    it('o app reaberto com outra máquina escolhida ainda sabe que a criação de lá leva o áudio', async () => {
      calls.create.mockRejectedValue(httpError(500));
      await beginAttempt('server-a', { ...input, attachments: [attachment] });
      _resetNewConversationForTests();
      setDictationBusy([voice.id], false);
      useServers.setState({ activeId: 'server-b' });
      restoreAttempts();
      expect(waiting()).toEqual([]);
      discardAttempt('server-a', attempt()!.id);
      expect(waiting()).toEqual(['v1']);
    });

    it('o que já tinha subido e o servidor apagou sobe de novo da cópia do aparelho', async () => {
      calls.upload.mockResolvedValueOnce({ path: '/up/velho.m4a' }).mockRejectedValueOnce(new Error('offline'))
        .mockResolvedValueOnce({ path: '/up/novo.m4a' }).mockResolvedValueOnce({ path: '/up/tela.png' });
      const photo = { uri: 'file:///docs/draft-attachments/1-2.png', name: 'tela.png', mime: 'image/png', kind: 'image' as const };
      await beginAttempt('server-a', { ...input, attachments: [attachment, photo] });
      await sendFirstInput('server-a', attempt()!.id);
      expect(calls.send).not.toHaveBeenCalled();
      vi.stubGlobal('fetch', vi.fn(async () => new Response(null, { status: 404 })));
      await sendFirstInput('server-a', attempt()!.id);
      const sent = calls.send.mock.calls[0][2] as string;
      expect(sent).toContain('/up/novo.m4a');
      expect(sent).not.toContain('/up/velho.m4a');
    });
  });

  it('nome reaproveitado: o rascunho que ficou da sessão antiga não tira o anexo da primeira mensagem', async () => {
    calls.create.mockImplementation(async () => ({ name: 'hangar-2', state: 'idle' }));
    writeDraft('server-a', 'hangar-2', { version: 1, text: 'texto velho', revision: 3, transcript: '/antiga.jsonl', attachments: [], submission: null });
    calls.upload.mockResolvedValue({ path: '/up/pacote.zip' });
    const attachment = { uri: 'file:///docs/draft-attachments/1-1.zip', name: 'pacote.zip', mime: 'application/zip', kind: 'file' as const };
    await beginAttempt('server-a', { ...input, attachments: [attachment] });
    const created = attempt()!;
    await sendFirstInput('server-a', created.id);
    expect(calls.send).toHaveBeenCalledExactlyOnceWith(serverA, 'hangar-2', expect.stringContaining('/up/pacote.zip'));
    expect(readRecoverableDraft('server-a', 'hangar-2')).toMatchObject({ text: 'texto velho' });
  });

  it('nome reaproveitado: o envio incerto que ficou da sessão antiga vira rascunho anterior, não some', async () => {
    calls.create.mockImplementation(async () => ({ name: 'hangar-2', state: 'idle' }));
    writeDraft('server-a', 'hangar-2', { version: 1, text: '', revision: 2, transcript: '/antiga.jsonl', attachments: [],
      submission: { text: 'faz o deploy', draftRevision: 1, status: 'unknown', startedAt: 1 } });
    await beginAttempt('server-a', input);
    expect(readRecoverableDraft('server-a', 'hangar-2')).toMatchObject({ text: 'faz o deploy', submission: null });
  });

  it('vídeo escolhido antes da sessão espera a mídia e a primeira mensagem leva os quadros e a fala', async () => {
    calls.upload.mockResolvedValue({ path: '/up/v.mp4', media: 'pending', media_id: 'm1' });
    calls.media.mockResolvedValue({ frames: ['/up/q1.jpg'], transcript: 'oi\nvoce' });
    const attachment = { uri: 'file:///docs/draft-attachments/1-1.mp4', name: 'v.mp4', mime: 'video/mp4', kind: 'file' as const };
    await beginAttempt('server-a', { ...input, attachments: [attachment] });
    const created = attempt()!;
    await sendFirstInput('server-a', created.id);
    expect(calls.media).toHaveBeenCalledExactlyOnceWith(serverA, created.sessionName, 'm1', undefined);
    const sent = calls.send.mock.calls[0][2] as string;
    expect(sent).toContain('/up/v.mp4 📎 ');
    expect(sent).toContain('/up/q1.jpg');
    expect(sent).toContain('oi voce');
  });

  it('vídeo removido do rascunho durante a espera da mídia não volta para ele', async () => {
    calls.upload.mockResolvedValue({ path: '/up/v.mp4', media: 'pending', media_id: 'm1' });
    const attachment = { uri: 'file:///docs/draft-attachments/1-1.mp4', name: 'v.mp4', mime: 'video/mp4', kind: 'file' as const };
    await beginAttempt('server-a', { ...input, text: '', attachments: [attachment] });
    const created = attempt()!;
    calls.media.mockImplementation(async () => {
      memory.delete(`draft.v1:server-a::${created.sessionName}`);
      return { frames: ['/up/q1.jpg'], transcript: '' };
    });
    await sendFirstInput('server-a', created.id);
    expect(readDraft('server-a', created.sessionName!)?.attachments ?? []).toEqual([]);
  });

  it('vídeo cuja mídia não vem manda só o caminho', async () => {
    calls.upload.mockResolvedValue({ path: '/up/v.mp4', media: 'pending', media_id: 'm1' });
    calls.media.mockResolvedValue(null);
    const attachment = { uri: 'file:///docs/draft-attachments/1-1.mp4', name: 'v.mp4', mime: 'video/mp4', kind: 'file' as const };
    await beginAttempt('server-a', { ...input, attachments: [attachment] });
    const created = attempt()!;
    await sendFirstInput('server-a', created.id);
    expect(calls.send.mock.calls[0][2]).toMatch(/\/up\/v\.mp4$/);
  });

  it('vários anexos sobem um por vez, na ordem da escolha, e a primeira mensagem cita todos', async () => {
    calls.upload.mockImplementation(async (_server, _session, meta: { name: string }) => ({ path: `/up/${meta.name}` }));
    const attachments = [
      { uri: 'file:///docs/draft-attachments/1-1.zip', name: 'pacote.zip', mime: 'application/zip', kind: 'file' as const },
      { uri: 'file:///docs/draft-attachments/1-2.png', name: 'tela.png', mime: 'image/png', kind: 'image' as const },
    ];
    await beginAttempt('server-a', { ...input, attachments });
    const created = attempt()!;
    await sendFirstInput('server-a', created.id);
    expect(calls.upload.mock.calls.map((call) => call[2].name)).toEqual(['pacote.zip', 'tela.png']);
    expect(calls.send).toHaveBeenCalledExactlyOnceWith(serverA, created.sessionName,
      `oi — 📎 ${m.board_arquivo()}: /up/pacote.zip 📎 ${m.board_imagem()}: /up/tela.png`);
  });

  it('o segundo anexo só começa a subir depois do primeiro, e a mensagem espera os dois', async () => {
    const releases: Array<() => void> = [];
    calls.upload.mockImplementation((_server, _session, meta: { name: string }) =>
      new Promise((resolve) => { releases.push(() => resolve({ path: `/up/${meta.name}` })); }));
    const attachments = [
      { uri: 'file:///docs/draft-attachments/1-1.zip', name: 'pacote.zip', mime: 'application/zip', kind: 'file' as const },
      { uri: 'file:///docs/draft-attachments/1-2.png', name: 'tela.png', mime: 'image/png', kind: 'image' as const },
    ];
    await beginAttempt('server-a', { ...input, attachments });
    const created = attempt()!;
    const sending = sendFirstInput('server-a', created.id);
    await vi.waitFor(() => expect(calls.upload).toHaveBeenCalledTimes(1));
    releases[0]();
    await vi.waitFor(() => expect(calls.upload).toHaveBeenCalledTimes(2));
    expect(calls.send).not.toHaveBeenCalled();
    releases[1]();
    await sending;
    expect(calls.send).toHaveBeenCalledOnce();
  });

  it('anexo tirado do rascunho da conversa não sobe nem entra na primeira mensagem', async () => {
    calls.upload.mockImplementation(async (_server, _session, meta: { name: string }) => ({ path: `/up/${meta.name}` }));
    const attachments = [
      { uri: 'file:///docs/draft-attachments/1-1.zip', name: 'pacote.zip', mime: 'application/zip', kind: 'file' as const },
      { uri: 'file:///docs/draft-attachments/1-2.png', name: 'tela.png', mime: 'image/png', kind: 'image' as const },
    ];
    await beginAttempt('server-a', { ...input, attachments });
    const created = attempt()!;
    const draft = readDraft('server-a', created.sessionName!)!;
    writeDraft('server-a', created.sessionName!, { ...draft, attachments: draft.attachments.filter((a) => a.name !== 'tela.png') });
    await sendFirstInput('server-a', created.id);
    const expected = `oi — 📎 ${m.board_arquivo()}: /up/pacote.zip`;
    expect(calls.upload.mock.calls.map((call) => call[2].name)).toEqual(['pacote.zip']);
    expect(calls.send).toHaveBeenCalledExactlyOnceWith(serverA, created.sessionName, expected);
  });

  it('com o rascunho apagado na conversa, o reenvio recria só com o que subiu', async () => {
    calls.upload.mockImplementationOnce(async () => ({ path: '/up/pacote.zip' })).mockRejectedValueOnce(new Error('offline'));
    const attachments = [
      { uri: 'file:///docs/draft-attachments/1-1.zip', name: 'pacote.zip', mime: 'application/zip', kind: 'file' as const },
      { uri: 'file:///docs/draft-attachments/1-2.png', name: 'tela.png', mime: 'image/png', kind: 'image' as const },
    ];
    await beginAttempt('server-a', { ...input, attachments });
    const created = attempt()!;
    memory.delete(`draft.v1:server-a::${created.sessionName}`);
    await sendFirstInput('server-a', created.id);
    expect(calls.send).not.toHaveBeenCalled();
    expect(readDraft('server-a', created.sessionName!)?.attachments.map((a) => a.name)).toEqual(['pacote.zip']);
  });

  it('um anexo que falha segura a mensagem; a repetição sobe só o que faltou', async () => {
    const attachments = [
      { uri: 'file:///docs/draft-attachments/1-1.zip', name: 'pacote.zip', mime: 'application/zip', kind: 'file' as const },
      { uri: 'file:///docs/draft-attachments/1-2.png', name: 'tela.png', mime: 'image/png', kind: 'image' as const },
    ];
    calls.upload.mockResolvedValueOnce({ path: '/up/pacote.zip' }).mockRejectedValueOnce(new Error('grande demais'));
    await beginAttempt('server-a', { ...input, attachments });
    const created = attempt()!;
    await sendFirstInput('server-a', created.id);
    expect(calls.send).not.toHaveBeenCalled();
    expect(issue()).toEqual({ kind: 'local', message: m.nova_conversa_anexo_falhou({ erro: 'grande demais' }) });
    expect(attempt()).toMatchObject({ phase: 'created', attachments });
    expect(readDraft('server-a', created.sessionName!)?.attachments.map((a) => a.uri)).toEqual(attachments.map((a) => a.uri));

    calls.upload.mockResolvedValueOnce({ path: '/up/tela.png' });
    await sendFirstInput('server-a', created.id);
    expect(calls.upload.mock.calls.map((call) => call[2].name)).toEqual(['pacote.zip', 'tela.png', 'tela.png']);
    expect(calls.send).toHaveBeenCalledExactlyOnceWith(serverA, created.sessionName, expect.stringMatching(/\/up\/pacote\.zip .*\/up\/tela\.png$/));
  });

  it('tentativa gravada pela versão anterior, com um anexo só em `attachment`, ainda sobe e cita o anexo', async () => {
    const attachment = { uri: 'file:///docs/draft-attachments/1-1.zip', name: 'pacote.zip', mime: 'application/zip', kind: 'file' as const };
    memory.set('create.attempt.v1:server-a', JSON.stringify({
      id: 'legado', serverId: 'server-a', text: 'oi', phase: 'created', sessionName: 'mobile',
      body: { name: 'mobile', cwd: '/repo/mobile', provider: 'codex' }, attachment,
    }));
    calls.upload.mockResolvedValue({ path: '/up/pacote.zip' });
    expect(restoreAttempt('server-a')?.id).toBe('legado');
    expect(readDraft('server-a', 'mobile')?.attachments).toEqual([attachment]);
    await sendFirstInput('server-a', 'legado');
    expect(calls.upload).toHaveBeenCalledExactlyOnceWith(serverA, 'mobile',
      { name: 'pacote.zip', type: 'application/zip', size: 4096 }, { fromDisk: attachment.uri });
    expect(calls.send).toHaveBeenCalledExactlyOnceWith(serverA, 'mobile', `oi — 📎 ${m.board_arquivo()}: /up/pacote.zip`);
  });

  it('persiste sessão antes do input; dois toques usam snapshot único e só ACK permite finalizar', async () => {
    const ack = Promise.withResolvers<void>();
    calls.send.mockImplementation(() => {
      expect(stored()).toMatchObject({ phase: 'sending', sessionName: attempt()!.sessionName, text: 'oi' });
      expect(JSON.parse(memory.get(`draft.v1:server-a::${attempt()!.sessionName}`)!).submission)
        .toMatchObject({ text: 'oi', status: 'sending' });
      return ack.promise;
    });
    await beginAttempt('server-a', input);
    const created = attempt()!;
    const first = sendFirstInput('server-a', created.id);
    const second = sendFirstInput('server-a', created.id);
    expect(first).toBe(second);
    confirmFirstInput(created.id);
    expect(stored().phase).toBe('sending');
    expect(calls.send).toHaveBeenCalledOnce();
    expect(calls.send).toHaveBeenCalledWith(serverA, created.sessionName, 'oi');
    useServers.setState({ activeId: 'server-b' });
    ack.resolve(); await first;
    expect(attempt()).toMatchObject({ phase: 'sent', text: 'oi', sessionName: created.sessionName });
    expect(attempt('server-b')).toBeUndefined();
    expect(readFirstInput('server-b', created.sessionName!)).toBeNull();
    expect(readFirstInput('server-a', 'outra')).toBeNull();
    expect(readFirstInput('server-a', created.sessionName!)).toEqual(attempt());
    confirmFirstInput('outro-id');
    expect(attempt()?.id).toBe(created.id);
    confirmFirstInput(created.id);
    expect(readFirstInput('server-a', created.sessionName!)).toBeNull();
    expect(memory.has('create.attempt.v1:server-a')).toBe(false);
    expect(readDraft('server-a', created.sessionName!)?.text).toBe('');
  });

  it('input recusado mantém sessão/texto e nova ação envia nela sem outro create', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    calls.send.mockRejectedValueOnce(httpError(404, 'sessão indisponível'));
    await sendFirstInput('server-a', created.id);
    expect(attempt()).toMatchObject({ id: created.id, phase: 'created', text: 'oi', sessionName: created.sessionName });
    expect(issue()?.kind).toBe('rejected');
    expect(readDraft('server-a', created.sessionName!)).toMatchObject({ text: 'oi', submission: { text: 'oi', status: 'rejected' } });
    confirmFirstInput(created.id);
    expect(attempt()?.id).toBe(created.id);
    await beginAttempt('server-a', { ...input, text: 'nova edição' });
    await sendFirstInput('server-a', created.id);
    expect(calls.create).toHaveBeenCalledOnce();
    expect(calls.send).toHaveBeenCalledTimes(2);
    expect(calls.send.mock.calls[1]).toEqual([serverA, created.sessionName, 'oi']);
    expect(attempt()?.phase).toBe('sent');
  });

  describe('menções da primeira mensagem', () => {
    const text = 'avisa @api e @site e pede ao Opus';
    const session = (name: string, machine: string, serverId: string): DraftContextRef => ({
      kind: 'session', draftId: `d-${name}`, serverId, target: `${machine}::${name}`, name, machine, machineLabel: machine, token: `@${name}`, comment: '',
    });
    const refs: DraftContextRef[] = [
      session('api', 'pc-a', 'server-a'), session('site', 'pc-b', 'server-b'),
      { kind: 'model', draftId: 'd-m', serverId: 'server-a', provider: 'claude', model: 'opus', label: 'Opus', account: '/casa', accountLabel: 'Casa', token: 'Opus', comment: '' },
    ];
    const tray = () => contextRefsSnapshot(contextRefsKey('server-a', attempt()!.sessionName!)).map((r) => ('token' in r ? r.token : r.kind));
    beforeEach(() => useContextRefs.setState({ drafts: {} }));

    it('vão no texto com o alvo visto da máquina onde a conversa nasceu, e não ficam na bandeja dela', async () => {
      await beginAttempt('server-a', { ...input, text, refs });
      const created = attempt()!;
      expect(readDraft('server-a', created.sessionName!)?.text).toBe(text);
      await sendFirstInput('server-a', created.id);
      const sent = splitContextRefs(calls.send.mock.calls[0][2])!;
      expect(sent.typed).toBe(text);
      expect(sent.refs).toMatchObject([
        { kind: 'session', target: 'api' }, { kind: 'session', target: 'pc-b::site' },
        { kind: 'model', model: 'opus', account: '/casa' },
      ]);
      expect(tray()).toEqual([]);
      expect(readDraft('server-a', created.sessionName!)?.text).toBe('');
    });

    it('a menção já escrita na mensagem seguinte fica quando a primeira é entregue', async () => {
      await beginAttempt('server-a', { ...input, text, refs });
      const created = attempt()!;
      calls.send.mockImplementationOnce(async () => {
        const draft = readDraft('server-a', created.sessionName!)!;
        writeDraft('server-a', created.sessionName!, { ...draft, text: 'e pergunta ao @api', revision: draft.revision + 1 });
      });
      await sendFirstInput('server-a', created.id);
      expect(attempt()?.phase).toBe('sent');
      expect(tray()).toEqual(['@api']);
    });

    it('reenvio depois de apagar o texto na conversa limpa o campo ao ser entregue', async () => {
      await beginAttempt('server-a', { ...input, text, refs });
      const created = attempt()!;
      memory.delete([...memory.keys()].find((key) => key.startsWith('draft.v1:'))!);
      await sendFirstInput('server-a', created.id);
      expect(attempt()?.phase).toBe('sent');
      expect(readDraft('server-a', created.sessionName!)?.text).toBe('');
    });

    it('a conta trocada na bandeja depois de uma recusa continua na recusa seguinte', async () => {
      await beginAttempt('server-a', { ...input, text, refs });
      const created = attempt()!;
      const key = contextRefsKey('server-a', created.sessionName!);
      calls.send.mockRejectedValue(httpError(404, 'sessão indisponível'));
      await sendFirstInput('server-a', created.id);
      useContextRefs.setState((s) => ({ drafts: { ...s.drafts, [key]: s.drafts[key].map((r) => (r.kind === 'model' ? { ...r, account: '/trabalho' } : r)) } }));
      await sendFirstInput('server-a', created.id);
      expect(contextRefsSnapshot(key).flatMap((r) => (r.kind === 'model' ? [r.account] : []))).toEqual(['/trabalho']);
    });

    it('com o envio recusado ou o app reaberto, esperam na bandeja da sessão junto do texto', async () => {
      await beginAttempt('server-a', { ...input, text, refs });
      const created = attempt()!;
      calls.send.mockRejectedValueOnce(httpError(404, 'sessão indisponível'));
      await sendFirstInput('server-a', created.id);
      expect(readDraft('server-a', created.sessionName!)?.text).toBe(text);
      expect(tray()).toEqual(['@api', '@site', 'Opus']);
      _resetNewConversationForTests();
      useContextRefs.setState({ drafts: {} });
      restoreAttempt('server-a');
      expect(tray()).toEqual(['@api', '@site', 'Opus']);
    });
  });

  it('503 com código anterior à escrita é recusa no primeiro envio, igual ao rascunho', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    calls.send.mockRejectedValueOnce(Object.assign(httpError(503, '503: ator doente'), { code: 'runtime_unhealthy' }));
    await sendFirstInput('server-a', created.id);
    expect(attempt()).toMatchObject({ id: created.id, phase: 'created', text: 'oi' });
    expect(issue()?.kind).toBe('rejected');
    expect(readDraft('server-a', created.sessionName!)).toMatchObject({ text: 'oi', submission: { text: 'oi', status: 'rejected' } });
    expect(calls.send).toHaveBeenCalledOnce();
  });

  it('503 server_starting no primeiro envio é recusa dita em frase, sem o código cru', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    calls.send.mockRejectedValueOnce(Object.assign(httpError(503, '503: server_starting'), { code: 'server_starting' }));
    await sendFirstInput('server-a', created.id);
    expect(issue()).toEqual({ kind: 'rejected', message: m.nova_conversa_envio_servidor_subindo() });
    expect(issue()?.message).not.toContain('server_starting');
    expect(readDraft('server-a', created.sessionName!)).toMatchObject({ text: 'oi', submission: { text: 'oi', status: 'rejected' } });
  });

  it('503 runtime_reply_lost no primeiro envio continua incerto', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    calls.send.mockRejectedValueOnce(Object.assign(httpError(503), { code: 'runtime_reply_lost' }));
    await sendFirstInput('server-a', created.id);
    expect(stored()).toMatchObject({ phase: 'send_unknown', text: 'oi' });
    expect(issue()?.kind).toBe('unknown');
    expect(readDraft('server-a', created.sessionName!)?.submission?.status).toBe('unknown');
  });

  it.each([new TypeError('offline'), new Error('sem status'), httpError(503), httpError(408)])(
    'input incerto conserva snapshot após reabertura e não repete automaticamente (%s)', async (cause) => {
      await beginAttempt('server-a', input);
      const created = attempt()!;
      calls.send.mockRejectedValueOnce(cause);
      await sendFirstInput('server-a', created.id);
      expect(stored()).toMatchObject({ phase: 'send_unknown', text: 'oi' });
      expect(readDraft('server-a', created.sessionName!)?.submission?.status).toBe('unknown');
      _resetNewConversationForTests();
      expect(readFirstInput('server-a', created.sessionName!)?.phase).toBe('send_unknown');
      expect(issue()?.kind).toBe('unknown');
      await beginAttempt('server-a', input);
      await sendFirstInput('server-a', created.id);
      confirmFirstInput(created.id);
      expect(attempt()?.phase).toBe('send_unknown');
      expect(calls.send).toHaveBeenCalledOnce();
      expect(calls.create).toHaveBeenCalledOnce();
    },
  );

  it('consulta histórico/fila no destino original sem confirmar pelo texto igual nem reenviar', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    calls.send.mockRejectedValueOnce(httpError(502));
    await sendFirstInput('server-a', created.id);
    useServers.setState({ activeId: 'server-b' });
    const history = [{ kind: 'user_msg', text: 'oi', id: 'outro-envio' }];
    calls.history.mockResolvedValue(history);
    await recoverAttempt('server-a');
    expect(calls.history).toHaveBeenCalledWith(created.sessionName, 120, undefined, 10000, serverA);
    expect(issue()).toMatchObject({ kind: 'unknown', events: history });
    expect(attempt()?.phase).toBe('send_unknown');
    confirmFirstInput(created.id);
    expect(attempt()?.phase).toBe('send_unknown');
    calls.history.mockResolvedValueOnce([]);
    await recoverAttempt('server-a');
    expect(issue()).toMatchObject({ kind: 'unknown', events: [] });
    expect(attempt()?.phase).toBe('send_unknown');
    calls.history.mockRejectedValueOnce(httpError(404));
    await recoverAttempt('server-a');
    expect(issue()?.kind).toBe('recover_failed');
    expect(attempt()?.phase).toBe('send_unknown');
    expect(calls.send).toHaveBeenCalledOnce();
  });

  it('abandono explícito remove só send_unknown e preserva rascunho e outro servidor', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    expect(abandonUnknownAttempt('server-a', created.id)).toBe(false);
    calls.send.mockRejectedValueOnce(new TypeError('offline'));
    await sendFirstInput('server-a', created.id);
    await beginAttempt('server-b', { ...input, text: 'outro destino' });
    const draft = readDraft('server-a', created.sessionName!);
    expect(abandonUnknownAttempt('server-a', 'id-antigo')).toBe(false);
    expect(abandonUnknownAttempt('server-a', created.id)).toBe(true);
    expect(attempt()).toBeUndefined();
    expect(memory.has('create.attempt.v1:server-a')).toBe(false);
    expect(issue()).toBeNull();
    expect(readDraft('server-a', created.sessionName!)).toEqual(draft);
    expect(attempt('server-b')?.text).toBe('outro destino');
    expect(calls.send).toHaveBeenCalledOnce();
  });

  it('abandono não remove tentativa sent nem inexistente', async () => {
    expect(abandonUnknownAttempt('server-a', 'ausente')).toBe(false);
    await beginAttempt('server-a', input);
    const created = attempt()!;
    await sendFirstInput('server-a', created.id);
    expect(attempt()?.phase).toBe('sent');
    expect(abandonUnknownAttempt('server-a', created.id)).toBe(false);
    expect(stored().phase).toBe('sent');
  });

  it('abandono durante consulta em voo não remove nem envia; depois pode ser explícito', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    calls.send.mockRejectedValueOnce(new TypeError('offline'));
    await sendFirstInput('server-a', created.id);
    const history = Promise.withResolvers<[]>();
    calls.history.mockReturnValueOnce(history.promise);
    const recovery = recoverAttempt('server-a');
    expect(abandonUnknownAttempt('server-a', created.id)).toBe(false);
    expect(stored().phase).toBe('send_unknown');
    expect(attempt()?.id).toBe(created.id);
    history.resolve([]);
    await recovery;
    expect(abandonUnknownAttempt('server-a', created.id)).toBe(true);
    expect(calls.send).toHaveBeenCalledOnce();
  });

  it('falha ao remover chave conserva tentativa no disco e na memória e mostra erro', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    calls.send.mockRejectedValueOnce(new TypeError('offline'));
    await sendFirstInput('server-a', created.id);
    const unknown = attempt();
    failWrites.remove = true;
    expect(abandonUnknownAttempt('server-a', created.id)).toBe(false);
    expect(attempt()).toBe(unknown);
    expect(stored()).toMatchObject({ id: created.id, phase: 'send_unknown' });
    expect(issue()).toMatchObject({ kind: 'local' });
    expect(calls.send).toHaveBeenCalledOnce();
  });

  it('falha de persistência antes do input impede POST; depois do ACK preserva incerteza', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    failWrites.on = true;
    await sendFirstInput('server-a', created.id);
    expect(calls.send).not.toHaveBeenCalled();
    expect(attempt()?.phase).toBe('created');
    expect(issue()?.kind).toBe('local');
    failWrites.on = false;
    calls.send.mockImplementation(async () => { failWrites.on = true; });
    await sendFirstInput('server-a', created.id);
    expect(stored().phase).toBe('sending');
    expect(issue()?.kind).toBe('local');
    confirmFirstInput(created.id);
    expect(attempt()?.id).toBe(created.id);
    failWrites.on = false;
    _resetNewConversationForTests();
    expect(readFirstInput('server-a', created.sessionName!)?.phase).toBe('send_unknown');
    await sendFirstInput('server-a', created.id);
    expect(calls.send).toHaveBeenCalledOnce();
  });

  it('falha só no draft antes do input mostra erro local sem declarar envio incerto', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    failWrites.drafts = true;
    await sendFirstInput('server-a', created.id);
    expect(calls.send).not.toHaveBeenCalled();
    expect(attempt()?.phase).toBe('created');
    expect(issue()?.kind).toBe('local');
  });

  it('ACK recebido seguido de falha no draft registra sent com aviso local', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    calls.send.mockImplementation(async () => { failWrites.drafts = true; });
    await sendFirstInput('server-a', created.id);
    expect(calls.send).toHaveBeenCalledOnce();
    expect(attempt()?.phase).toBe('sent');
    expect(issue()?.kind).toBe('local');
  });

  it('ACK tardio não apaga texto de tentativa nova nem altera seu destino', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    await sendFirstInput('server-a', created.id);
    confirmFirstInput(created.id);
    // A sessão criada já está na lista: a tentativa nova ganha outro nome.
    calls.sessions.mockResolvedValue([{ name: created.sessionName!, state: 'idle' }]);
    await beginAttempt('server-a', { ...input, text: 'nova edição' });
    const next = attempt()!;
    confirmFirstInput(created.id);
    await sendFirstInput('server-a', created.id);
    expect(attempt()).toMatchObject({ id: next.id, phase: 'created', text: 'nova edição' });
    expect(calls.send).toHaveBeenCalledOnce();
    expect(readFirstInput('server-a', created.sessionName!)).toBeNull();
  });

  it('ACK do primeiro input conserva edição posterior na sessão real após confirmar a transferência', async () => {
    await beginAttempt('server-a', input);
    const created = attempt()!;
    expect(readDraft('server-a', created.sessionName!)?.text).toBe('oi');
    const ack = Promise.withResolvers<void>();
    calls.send.mockReturnValue(ack.promise);
    const sending = sendFirstInput('server-a', created.id);
    const current = readDraft('server-a', created.sessionName!)!;
    writeDraft('server-a', created.sessionName!, { ...current, text: 'edição posterior', revision: current.revision + 1 });
    ack.resolve(); await sending;
    confirmFirstInput(created.id);
    _resetNewConversationForTests();
    expect(readDraft('server-a', created.sessionName!)).toMatchObject({ text: 'edição posterior', submission: null });
    expect(readFirstInput('server-a', created.sessionName!)).toBeNull();
    expect(calls.send).toHaveBeenCalledOnce();
  });
});
