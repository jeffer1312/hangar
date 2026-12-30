import { createHmac } from 'node:crypto';
import { describe, test, expect, vi, beforeEach, afterEach } from 'vitest';
import { composeWithContextRefs, configureApi, configureDiag, definirSemPrazo, esquecerRota, registrarSucesso } from '@hangar/core';
import type { ChatEvent } from '@hangar/core';
import { chatStore, resetCreatedChat, syncChatTranscripts, _resetChatsForTests, filaCount, setChatsForeground, submitConversationDraft, isSubmitting } from './chat';
import * as m from '@hangar/core/src/paraglide/messages';
import { attachDictationPath, readDraft, writeDraft } from './drafts';
import { takeChatOpenFields } from '../net/chatOpen';
import { trimMemoryOnWarning } from '../net/memoryTrim';
import { recoverLetteredPicks, useLetteredPicks } from './letteredPicks';
const disk = vi.hoisted(() => ({ values: new Map<string, string>(), fail: false }));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: (key: string) => disk.values.get(key),
  set: (key: string, value: string) => { if (disk.fail) throw new Error('disk'); disk.values.set(key, value); },
  remove: (key: string) => { disk.values.delete(key); }, getAllKeys: () => [...disk.values.keys()],
}) }));
const servidores = vi.hoisted(() => ({
  lista: [] as { id: string; label: string; baseUrl: string; token: string; lan?: { url: string; id: string } }[],
}));
vi.mock('./servers', () => ({ useServers: { getState: () => ({ servers: servidores.lista }) } }));
const toasts = vi.hoisted(() => ({ mod: vi.fn() }));
vi.mock('../ui/Toast', () => ({ toast: toasts }));

// EventSource falso injetado via configureApi (mesmo padrão de sessions.test.ts)
type FakeES = {
  url: string;
  listeners: Record<string, ((e: { data: string; lastEventId?: string }) => void)[]>;
  close: ReturnType<typeof vi.fn>;
  trigger: (type: string, data: string, lastEventId?: string) => void;
  fail: (error?: unknown) => void;
  readyState: number;
  onerror: ((e: unknown) => void) | null;
};

let created: FakeES[] = [];

function fakeCreateEventSource(url: string): unknown {
  const fake: FakeES = {
    url,
    listeners: {},
    close: vi.fn(),
    trigger(type, data, lastEventId) {
      (this.listeners[type] ?? []).forEach((fn) =>
        fn({ data, ...(lastEventId ? { lastEventId } : {}) }),
      );
    },
    fail(error = new Error('tcp')) {
      this.onerror?.(error);
    },
    readyState: 1,
    onerror: null as ((e: unknown) => void) | null,
  };
  created.push(fake);
  return {
    addEventListener(type: string, fn: (e: never) => void) {
      (fake.listeners[type] ??= []).push(fn as never);
    },
    close: fake.close,
    // setter do store escreve AQUI; fake.fail() lê daqui
    get onerror() {
      return null;
    },
    set onerror(fn: ((e: unknown) => void) | null) {
      fake.onerror = fn;
    },
    get onopen() {
      return (fake as unknown as { _onopen: ((e: unknown) => void) | null })._onopen ?? null;
    },
    set onopen(fn: ((e: unknown) => void) | null) {
      (fake as unknown as { _onopen: ((e: unknown) => void) | null })._onopen = fn;
      if (fn) (fake.listeners['open'] ??= []).push(fn as never);
    },
    get readyState() {
      return fake.readyState;
    },
  };
}

// fetch falso pro /history — pilha de respostas por ordem de chamada
let historyResponses: ChatEvent[][] = [];
let historyCalls = 0;

function ev(partial: Partial<ChatEvent> & { id: string }): ChatEvent {
  return { kind: 'user_msg', text: partial.id, ts: 1_700_000_000, ...partial } as ChatEvent;
}

beforeEach(() => {
  disk.values.clear();
  disk.fail = false;
  servidores.lista = [
    { id: 'srv1', label: 'um', baseUrl: 'http://10.0.0.1:8765', token: 'tok' },
    { id: 'srv2', label: 'dois', baseUrl: 'http://10.0.0.2:8765', token: 'tok2' },
  ];
  // Queda simulada grava prazo no módulo: sem zerar, o teste seguinte nem chega ao POST.
  for (const s of servidores.lista) registrarSucesso(s.id);
  created = [];
  historyCalls = 0;
  historyResponses = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => {
      const body = historyResponses[Math.min(historyCalls, historyResponses.length - 1)] ?? [];
      historyCalls++;
      return new Response(JSON.stringify(body), { status: 200 });
    }),
  );
  configureApi({
    getBaseUrl: () => 'http://10.0.0.1:8765',
    getToken: () => 'tok',
    onUnauthorized: () => {},
    origin: null,
    createEventSource: fakeCreateEventSource as never,
  });
});

afterEach(() => {
  configureDiag({ registrar: () => {}, novoReq: () => '' });
  _resetChatsForTests();
  vi.unstubAllGlobals();
});

test('abrir entrega ao chat.opened provedor, superfície, rota, histórico e se a conversa já estava no aparelho', async () => {
  vi.useFakeTimers();
  try {
    const fields: unknown[] = [];
    configureApi({ getBaseUrl: () => 'http://10.0.0.1:8765', getToken: () => 'tok', onUnauthorized: () => {}, origin: null,
      createEventSource: ((url: string) => { fields.push(takeChatOpenFields()); return fakeCreateEventSource(url); }) as never });
    syncChatTranscripts([{ serverId: 'srv1', name: 'aberta', provider: 'codex', headless: true }]);
    historyResponses = [[ev({ id: 'a:1' }), ev({ id: 'a:2' })]];
    const chat = chatStore('srv1', 'aberta');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    chat.release();
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    chat.release();
    const opened = { provider: 'codex', surface: 'headless', route: 'principal', history: 2 };
    expect(fields).toEqual([{ ...opened, cache: 'cold' }, { ...opened, cache: 'warm' }]);
  } finally { vi.useRealTimers(); }
});

test('reabrir uma sessão com histórico vazio descarta a conversa anterior', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[ev({ id: 'old:1', text: 'Conversa anterior' })], []];
    const chat = chatStore('srv1', 'projeto');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events.map(event => event.text)).toEqual(['Conversa anterior']);
    chat.release();
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events).toEqual([]);
    chat.release();
  } finally { vi.useRealTimers(); }
});

test('criação confirmada e troca de transcript isolam mensagens e quadros atrasados', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[ev({ id: 'old:1' })], [], [ev({ id: 'new:1' })]];
    const chat = chatStore('srv1', 'projeto');
    syncChatTranscripts([{ serverId: 'srv1', name: 'projeto', jsonl: '/old.jsonl' }]);
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    const old = created[0];
    old.trigger('message', JSON.stringify(ev({ id: 'old:2' })), 'old:2');
    resetCreatedChat('srv1', 'projeto');
    expect(chat.use.getState().events).toEqual([]);
    old.trigger('message', JSON.stringify(ev({ id: 'old:3' })), 'old:3');
    old.trigger('state', JSON.stringify({ state: 'working' }));
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events).toEqual([]);
    expect(chat.use.getState().stateEvent).toBeNull();
    expect(created.at(-1)!.url).not.toContain('last_event_id');
    syncChatTranscripts([{ serverId: 'srv1', name: 'projeto', jsonl: '/new.jsonl' }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events.map(event => event.id)).toEqual(['new:1']);
    chat.release();
  } finally { vi.useRealTimers(); }
});

test('voltar a jsonl null com tracked false (/clear do agy) limpa a conversa aberta e recarrega ao nascer a nova', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[ev({ id: 'old:1', text: 'Antes do clear' })], [], [ev({ id: 'new:1', text: 'Depois do clear' })]];
    const chat = chatStore('srv1', 'agy-clear');
    syncChatTranscripts([{ serverId: 'srv1', name: 'agy-clear', jsonl: '/old.jsonl', tracked: true, provider: 'antigravity' }]);
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events.map(event => event.id)).toEqual(['old:1']);
    syncChatTranscripts([{ serverId: 'srv1', name: 'agy-clear', jsonl: null, tracked: false, provider: 'antigravity' }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events).toEqual([]);
    syncChatTranscripts([{ serverId: 'srv1', name: 'agy-clear', jsonl: '/new.jsonl', tracked: true, provider: 'antigravity' }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events.map(event => event.id)).toEqual(['new:1']);
    chat.release();
  } finally { vi.useRealTimers(); }
});

test('jsonl null com tracked false fora do Antigravity não limpa a conversa aberta', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[ev({ id: 'k:1', text: 'Conversa do Kimi' })]];
    const chat = chatStore('srv1', 'kimi-gap');
    syncChatTranscripts([{ serverId: 'srv1', name: 'kimi-gap', jsonl: '/k.jsonl', tracked: true, provider: 'kimi' }]);
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events.map(event => event.id)).toEqual(['k:1']);
    syncChatTranscripts([{ serverId: 'srv1', name: 'kimi-gap', jsonl: null, tracked: false, provider: 'kimi' }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events.map(event => event.id)).toEqual(['k:1']);
    chat.release();
  } finally { vi.useRealTimers(); }
});

test('identidade recebida antes de abrir o chat separa a próxima vida e preserva SSE durante GET vazio', async () => {
  syncChatTranscripts([{ serverId: 'srv1', name: 'projeto', jsonl: '/old', lifecycle_id: 'old' }]);
  historyResponses = [[ev({ id: 'old:1' })]];
  const chat = chatStore('srv1', 'projeto');
  chat.retain();
  await tick();
  expect(chat.use.getState().events.map(event => event.id)).toEqual(['old:1']);
  historyResponses = [[]];
  syncChatTranscripts([{ serverId: 'srv1', name: 'projeto', jsonl: '/new', lifecycle_id: 'new' }]);
  await tick();
  expect(chat.use.getState().events).toEqual([]);
  let complete!: (response: Response) => void;
  vi.mocked(fetch).mockImplementationOnce(() => new Promise<Response>(resolve => { complete = resolve; }));
  created.at(-1)!.trigger('message', JSON.stringify(ev({ id: 'cached:1' })));
  created.at(-1)!.trigger('reset', '{}');
  created.at(-1)!.trigger('message', JSON.stringify(ev({ id: 'new:1' })));
  complete(new Response('[]', { status: 200 }));
  await tick();
  expect(chat.use.getState().events.map(event => event.id)).toEqual(['new:1']);
  chat.release();
});

describe('abertura pelo fim da conversa', () => {
  const tail = Array.from({ length: 60 }, (_, i) => ev({ id: `t:${i}` }));
  const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 });
  const open = (short: () => Promise<Response>) => {
    _resetChatsForTests(0, 40);
    const whole = Promise.withResolvers<Response>();
    vi.stubGlobal('fetch', vi.fn((url: string) => (String(url).includes('limit=40&') || String(url).endsWith('limit=40') ? short() : whole.promise)));
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    return { chat, whole, state: chat.use.getState };
  };

  test('o fim aparece antes, sem entrar na conversa, e a cauda inteira toma o lugar dele', async () => {
    const { chat, whole, state } = open(async () => json(tail.slice(-40)));
    await vi.waitFor(() => expect(state().opening).toHaveLength(40));
    expect(state().loading).toBe(true);
    expect(state().events).toEqual([]);
    expect(created).toHaveLength(0);
    whole.resolve(json(tail));
    await vi.waitFor(() => expect(state().loading).toBe(false));
    expect(state().events.map((e) => e.id)).toEqual(tail.map((e) => e.id));
    expect(state().opening).toEqual([]);
    expect(created).toHaveLength(1);
    chat.release();
  });

  test('o fim que chega depois da cauda inteira é ignorado', async () => {
    const late = Promise.withResolvers<Response>();
    const { chat, whole, state } = open(() => late.promise);
    whole.resolve(json(tail));
    await vi.waitFor(() => expect(state().loading).toBe(false));
    late.resolve(json(tail.slice(-40)));
    await tick();
    expect(state().opening).toEqual([]);
    expect(state().events).toHaveLength(60);
    chat.release();
  });

  test('sair do app no meio da carga e voltar mostra o fim novo', async () => {
    let short = tail.slice(0, 40);
    const { chat, state } = open(async () => json(short));
    await vi.waitFor(() => expect(state().opening.at(-1)?.id).toBe('t:39'));
    chat.setForeground(false);
    short = tail.slice(-40);
    chat.setForeground(true);
    await vi.waitFor(() => expect(state().opening.at(-1)?.id).toBe('t:59'));
    expect(state().loading).toBe(true);
    chat.release();
  });

  test('durante a releitura, subir a lista não pede página antiga', async () => {
    historyResponses = [[ev({ id: 'a:1' })]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    vi.mocked(fetch).mockImplementationOnce(() => new Promise<Response>(() => {}));
    created.at(-1)!.trigger('reset', '{}');
    created.at(-1)!.trigger('message', JSON.stringify(ev({ id: 'new:1' })));
    expect(chat.use.getState()).toMatchObject({ loading: true, events: [{ id: 'new:1' }] });
    const asked = vi.mocked(fetch).mock.calls.length;
    chat.loadOlder();
    expect(chat.use.getState().olderLoading).toBe(false);
    expect(fetch).toHaveBeenCalledTimes(asked);
    chat.release();
  });

  test('a falha do fim não vira erro, e a recusa da cauda inteira vira', async () => {
    const { chat, whole, state } = open(async () => { throw new Error('caiu'); });
    await tick();
    expect(state()).toMatchObject({ loading: true, error: '' });
    whole.resolve(new Response('{}', { status: 404 }));
    await vi.waitFor(() => expect(state().error).not.toBe(''));
    expect(state()).toMatchObject({ loading: false, opening: [] });
    chat.release();
  });
});

describe('primeira leitura que falha', () => {
  beforeEach(() => { vi.useFakeTimers(); definirSemPrazo(() => true); });
  afterEach(() => { vi.useRealTimers(); definirSemPrazo(() => false); });
  const answers = (answer: () => Response) => {
    const fetchMock = vi.fn(async () => answer());
    vi.stubGlobal('fetch', fetchMock);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    return { chat, fetchMock, state: chat.use.getState };
  };
  const offline = (): Response => { throw new TypeError('Network request failed'); };
  const loaded = () => new Response(JSON.stringify([ev({ id: 'a:1' })]), { status: 200 });

  test.each([
    ['rede fora', offline],
    ['servidor subindo', () => new Response('{"detail":"server_starting"}', { status: 503 })],
  ])('%s por instantes: segue carregando e abre sozinha, sem aviso', async (_, down) => {
    let answer = down;
    const { chat, state } = answers(() => answer());
    await vi.advanceTimersByTimeAsync(0);
    expect(state()).toMatchObject({ loading: true, error: '' });
    answer = loaded;
    await vi.advanceTimersByTimeAsync(1_000);
    expect(state()).toMatchObject({ loading: false, error: '' });
    expect(state().events.map((e) => e.id)).toEqual(['a:1']);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(state().error).toBe('');
    chat.release();
  });

  test('queda longa mostra a frase simples e a conversa abre quando o servidor volta', async () => {
    let answer = offline;
    const { chat, state } = answers(() => answer());
    await vi.advanceTimersByTimeAsync(5_000);
    expect(state()).toMatchObject({ loading: false, error: m.chat_carga_tentando() });
    answer = loaded;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(state().error).toBe('');
    expect(state().events.map((e) => e.id)).toEqual(['a:1']);
    chat.release();
  });

  test('o fim da conversa que já apareceu não é coberto pelo aviso enquanto a cauda desce', async () => {
    _resetChatsForTests(0, 40);
    let up = false;
    const whole = Promise.withResolvers<Response>();
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (!up) return offline();
      return new URL(url).searchParams.get('limit') === '40' ? loaded() : whole.promise;
    }));
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    up = true;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(chat.use.getState()).toMatchObject({ loading: true, error: '' });
    expect(chat.use.getState().opening.map((e) => e.id)).toEqual(['a:1']);
    whole.resolve(loaded());
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState()).toMatchObject({ loading: false, error: '' });
    chat.release();
  });

  test('releitura que falha com a conversa na tela não a cobre', async () => {
    let answer = loaded;
    const { chat, state } = answers(() => answer());
    await vi.advanceTimersByTimeAsync(0);
    answer = offline;
    chat.setIdentity({ provider: 'claude', jsonl: '/p/a.jsonl' });
    await vi.advanceTimersByTimeAsync(10_000);
    expect(state()).toMatchObject({ loading: false, error: '' });
    expect(state().events.map((e) => e.id)).toEqual(['a:1']);
    chat.release();
  });

  test('tocar em tentar de novo troca o aviso pelo carregando e lê na hora', async () => {
    const { chat, fetchMock, state } = answers(offline);
    await vi.advanceTimersByTimeAsync(5_000);
    const asked = fetchMock.mock.calls.length;
    chat.retry();
    expect(state()).toMatchObject({ loading: true, error: '' });
    await vi.advanceTimersByTimeAsync(0);
    expect(fetchMock.mock.calls.length).toBeGreaterThan(asked);
    chat.release();
  });

  test('recusa aparece na hora e não é repetida', async () => {
    const { chat, fetchMock, state } = answers(() => new Response('{}', { status: 404 }));
    await vi.advanceTimersByTimeAsync(0);
    expect(state().loading).toBe(false);
    expect(state().error).not.toBe('');
    const asked = fetchMock.mock.calls.length;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(fetchMock).toHaveBeenCalledTimes(asked);
    chat.release();
  });

  test('sair da tela ou do app para as tentativas', async () => {
    const { chat, fetchMock, state } = answers(offline);
    await vi.advanceTimersByTimeAsync(0);
    const asked = fetchMock.mock.calls.length;
    chat.setForeground(false);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(fetchMock).toHaveBeenCalledTimes(asked);
    expect(state()).toMatchObject({ loading: true, error: '' });
    chat.setForeground(true);
    await vi.advanceTimersByTimeAsync(0);
    chat.release();
    const after = fetchMock.mock.calls.length;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(fetchMock).toHaveBeenCalledTimes(after);
  });
});

test('(a) history inicial + message novo via SSE = N+1 com ids únicos', async () => {
  vi.useFakeTimers();
  try {
    const e1 = ev({ id: 'a:1', kind: 'user_msg', text: 'oi' });
    const e2 = ev({ id: 'a:2', kind: 'assistant_msg', text: 'olá' });
    historyResponses = [[e1, e2]];

    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0); // loadHistory + connectSSE
    expect(chat.use.getState().events).toHaveLength(2);
    expect(created).toHaveLength(1);

    const e3 = ev({ id: 'a:3', kind: 'assistant_msg', text: 'terceiro' });
    created[0].trigger('message', JSON.stringify(e3), 'a:3');
    const events = chat.use.getState().events;
    expect(events).toHaveLength(3);
    expect(new Set(events.map((x) => x.id)).size).toBe(3);

    // retomada: a PRÓXIMA conexão (pós-erro) nasce com last_event_id do último transcript —
    // a primeira nunca tem (?last_event_id só entra na reconexão)
    created[0].fail();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(created).toHaveLength(2);
    expect(created[1].url).toContain('last_event_id=a%3A3');

    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('reenvio de cursor antigo não põe no fim da conversa o que a tela não tem', async () => {
  vi.useFakeTimers();
  const record = vi.fn();
  configureDiag({ registrar: record, novoReq: () => '' });
  try {
    historyResponses = [[ev({ id: 'u2', ts: 2_000 }), ev({ id: 'a2', kind: 'assistant_msg', text: 'resposta', ts: 2_001 })]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('message', JSON.stringify(ev({ id: 'a3', kind: 'assistant_msg', text: 'nova', ts: 3_000 })), 'stem:900');
    // O EventSource reconecta sozinho com o cursor velho, e o servidor reenvia o começo do transcript.
    created[0].trigger('open', '');
    created[0].trigger('message', JSON.stringify(ev({ id: 'u1', text: 'primeira', ts: null })), 'stem:10');
    created[0].trigger('message', JSON.stringify(ev({ id: 'a1', kind: 'assistant_msg', text: 'primeira resposta', ts: 1_000 })), 'stem:20');
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['u2', 'a2', 'a3']);
    expect(record.mock.calls.filter(([line]) => line.evento === 'chat.replay_dropped')).toHaveLength(1);
    // O que já está na tela volta no reenvio e atualiza no lugar, sem recuar o cursor.
    created[0].trigger('message', JSON.stringify(ev({ id: 'a2', kind: 'assistant_msg', text: 'resposta', ts: 2_001 })), 'stem:5');
    // A conexão alcança a posição aplicada: daí em diante, posição menor é a mensagem que o servidor segurou.
    created[0].trigger('message', JSON.stringify(ev({ id: 'a3', kind: 'assistant_msg', text: 'nova', ts: 3_000 })), 'stem:900');
    created[0].trigger('message', JSON.stringify(ev({ id: 'h', kind: 'assistant_msg', text: 'retida', ts: 1_000 })), 'stem:850');
    // Nota local da fila herda o id do quadro anterior: não é posição dela nem recua o cursor.
    created[0].trigger('message', JSON.stringify(ev({ id: 'local-n', kind: 'assistant_msg', text: 'nota', ts: null })), 'stem:850');
    created[0].fail();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(created[1].url).toContain('last_event_id=stem%3A900');
    // Reconexão sem nada novo depois do cursor: o retrato chega, e a mensagem retida vem depois dele.
    created[1].trigger('open', '');
    created[1].trigger('state', JSON.stringify({ state: 'working' }));
    created[1].trigger('message', JSON.stringify(ev({ id: 'h2', kind: 'assistant_msg', text: 'retida 2', ts: 1_000 })), 'stem:860');
    // Transcript novo (outro stem) começa do zero.
    created[1].trigger('message', JSON.stringify(ev({ id: 'n1', text: 'outra conversa', ts: null })), 'novo:5');
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['u2', 'a2', 'a3', 'h', 'local-n', 'h2', 'n1']);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('cauda que troca a conversa na volta do fundo esquece a posição aplicada', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[ev({ id: 'u2', ts: 2_000 })], [ev({ id: 'x1', ts: 5_000 })]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('message', JSON.stringify(ev({ id: 'a3', kind: 'assistant_msg', text: 'nova', ts: 3_000 })), 'stem:900');
    setChatsForeground(false);
    setChatsForeground(true);
    await vi.advanceTimersByTimeAsync(0);
    // O arquivo encolheu com o mesmo stem: a cauda sem costura troca a lista e a posição antiga não vale.
    created.at(-1)!.trigger('message', JSON.stringify(ev({ id: 'x2', text: 'depois', ts: null })), 'stem:150');
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['x1', 'x2']);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('entrada da fila já consumida que a tela não tem não vai para o fim da conversa', async () => {
  vi.useFakeTimers();
  try {
    const waiting = ev({ id: 'queued-q1', text: 'na fila', ts: null, queued_delivered: false });
    historyResponses = [[ev({ id: 'u1' }), waiting]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    // O reenvio da fila traz uma mensagem antiga, fora do trecho carregado, já consumida pelo agente.
    created[0].trigger('message', JSON.stringify(ev({ id: 'queued-velha', text: 'ta travado?', ts: null,
      queued_delivered: true, queued_consumed: true })), 'stem:900');
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['u1', 'queued-q1']);
    // A que está na tela e é consumida continua atualizando no lugar.
    created[0].trigger('message', JSON.stringify({ ...waiting, queued_delivered: true, queued_consumed: true }), 'stem:900');
    expect(chat.use.getState().events.find((e) => e.id === 'queued-q1')?.queued_consumed).toBe(true);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('volta do fundo põe na ordem do servidor o que faltou e tira a bolha da fila que saiu', async () => {
  vi.useFakeTimers();
  try {
    const said = (id: string) => ev({ id, kind: 'assistant_msg', text: id });
    historyResponses = [
      [ev({ id: 'u1' }), said('a1'), ev({ id: 'queued-q1', text: 'como estamos aqui?', ts: null, queued_delivered: false })],
      [ev({ id: 'u1' }), said('a1'), said('a2'), said('a3')],
    ];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    // a3 chegou ao vivo; a2 se perdeu, e a fila foi esvaziada no servidor com o app no fundo.
    created[0].trigger('message', JSON.stringify(said('a3')), 'stem:900');
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['u1', 'a1', 'queued-q1', 'a3']);
    setChatsForeground(false);
    setChatsForeground(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['u1', 'a1', 'a2', 'a3']);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('máquina sem identidade provada não derruba o chat e o SSE abre quando ela prova', async () => {
  vi.useFakeTimers();
  const target = { id: 'srv-rota', label: 'rota', baseUrl: 'http://10.0.0.3:8765', token: 'tok3',
    lan: { url: 'http://10.0.0.3:8765', id: 'maquina-3' } };
  servidores.lista = [target];
  let proves = false;
  vi.stubGlobal('fetch', vi.fn(async (input: string) => {
    const url = new URL(input);
    if (url.pathname === '/api/peers/prova') {
      if (!proves) return new Response('', { status: 503 });
      const prova = createHmac('sha256', target.token)
        .update(`${url.searchParams.get('desafio')}|${target.lan.id}`).digest('hex');
      return new Response(JSON.stringify({ identificador: target.lan.id, prova }), { status: 200 });
    }
    if (url.pathname === '/api/peers/identificador') {
      return new Response(JSON.stringify({ identificador: target.lan.id }), { status: 200 });
    }
    return new Response('[]', { status: 200 });
  }));
  const chat = chatStore(target.id, 'sess');
  try {
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(created).toHaveLength(0);
    expect(chat.use.getState()).toMatchObject({ loading: true, error: '' });

    proves = true;
    await vi.advanceTimersByTimeAsync(3_000);
    expect(chat.use.getState().error).toBe('');
    expect(created).toHaveLength(1);
    expect(created[0].url.startsWith(`${target.baseUrl}/api/sessions/sess/events`)).toBe(true);
  } finally {
    chat.release();
    esquecerRota(target.id);
    vi.useRealTimers();
  }
});

test('ingestão ativa não relê histórico de 5000 eventos para 200 mensagens sem fila', async () => {
  async function measure(size: number) {
    const reads = { id: 0, kind: 0, text: 0 };
    const history = Array.from({ length: size }, (_, i) => new Proxy(ev({
      id: `history:${i}`, kind: i % 2 ? 'assistant_msg' : 'user_msg', text: `histórico ${i}`,
    }), {
      get(target, key, receiver) {
        if (key === 'id' || key === 'kind' || key === 'text') reads[key]++;
        return Reflect.get(target, key, receiver);
      },
    }));
    // Instrumenta o corpo já desserializado na fronteira HTTP, não funções internas do store.
    vi.stubGlobal('fetch', vi.fn(async () => {
      const response = new Response(null, { status: 200 });
      response.json = async () => history;
      return response;
    }));
    const chat = chatStore('srv1', `active-${size}`);
    chat.retain();
    await tick();
    expect(chat.use.getState().events).toHaveLength(size);
    const original = chat.use.getState().events;
    const source = created.at(-1)!;
    reads.id = reads.kind = reads.text = 0;
    for (let i = 0; i < 200; i++) {
      source.trigger('message', JSON.stringify(ev({ id: `live:${i}`, text: `nova ${i}` })));
    }
    const append = { ...reads };
    reads.id = reads.kind = reads.text = 0;
    source.trigger('message', JSON.stringify(ev({ id: 'replace', kind: 'assistant_msg' })));
    for (let i = 0; i < 200; i++) {
      source.trigger('message', JSON.stringify(ev({ id: 'replace', kind: 'assistant_msg', text: `versão ${i}` })));
    }
    const replace = { ...reads };
    reads.id = reads.kind = reads.text = 0;
    vi.useFakeTimers();
    try {
      for (let i = 0; i < 200; i++) {
        source.trigger('preview', JSON.stringify({ text: `prévia ${i}` }));
        source.trigger('state', JSON.stringify({ session: `active-${size}`, state: 'working' }));
      }
      expect(chat.use.getState().preview).toBe('prévia 199');
    } finally {
      vi.clearAllTimers();
      vi.useRealTimers();
    }
    const previewState = { ...reads };
    reads.id = reads.kind = reads.text = 0;
    source.trigger('message', JSON.stringify(ev({ id: 'queued-new', text: 'fila sem correspondente' })));
    // O Proxy não conta comparações com os textos reais cacheados, ainda percorridos pelo sintético.
    const queued = { ...reads };
    const measured = { append, replace, previewState, queued };
    expect(chat.use.getState().events).toHaveLength(size + 202);
    expect(original).toHaveLength(size);
    expect(chat.use.getState().events[0]).toBe(history[0]);
    chat.release();
    return measured;
  }
  const short = await measure(50);
  const long = await measure(5000);
  console.info('ingestão ativa: leituras históricas em 200 mensagens', { short, long });
  for (const reads of Object.values(long)) expect(reads).toEqual({ id: 0, kind: 0, text: 0 });
  expect(long).toEqual(short);
}, 30_000);

test('bolha que a fila desistiu entra no horário em que foi enviada, não no fim', async () => {
  historyResponses = [[
    ev({ id: 'a', kind: 'assistant_msg', ts: 100 }),
    ev({ id: 'b', kind: 'assistant_msg', ts: 200 }),
    ev({ id: 'c', kind: 'assistant_msg', ts: 300 }),
  ]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const source = created[0];
  source.trigger('message', JSON.stringify(ev({ id: 'queued-gave-up', ts: undefined, queued_ts: 150, desistiu: true })));
  source.trigger('message', JSON.stringify(ev({ id: 'queued-before-window', ts: undefined, queued_ts: 50, desistiu: true })));
  source.trigger('message', JSON.stringify(ev({ id: 'queued-waiting', ts: undefined, queued_ts: 150 })));
  expect(chat.use.getState().events.map((e) => e.id))
    .toEqual(['queued-before-window', 'a', 'queued-gave-up', 'b', 'c', 'queued-waiting']);
  chat.release();
});

test('notice_update troca a nota que está na tela e ignora a que não foi carregada', async () => {
  const note = (count: number) => ev({ id: 'local-hookfail:1:0', kind: 'notice', text: 'hook_failed',
    hook_error: `Stop: x (falhou ${count} vezes)`, notice_meta: { key: 'hook:Stop', subject: 'Stop', count } });
  historyResponses = [[ev({ id: 'a' }), note(3), ev({ id: 'b', kind: 'assistant_msg' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const source = created[0];
  source.trigger('notice_update', JSON.stringify(note(4)));
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['a', 'local-hookfail:1:0', 'b']);
  expect(chat.use.getState().events[1].hook_error).toBe('Stop: x (falhou 4 vezes)');
  source.trigger('notice_update', JSON.stringify({ ...note(2), id: 'local-hookfail:9:9' }));
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['a', 'local-hookfail:1:0', 'b']);
  chat.release();
});

test('eventsRevision só conserva a revisão no append e invalida replace, remoção, histórico e reset', async () => {
  historyResponses = [
    [ev({ id: 'tail:1' })],
    // Servidor sem o cursor: o pedido da página volta sem o cabeçalho, e o app pede o histórico inteiro.
    [ev({ id: 'older:1' }), ev({ id: 'tail:1' })],
    [ev({ id: 'older:1' }), ev({ id: 'tail:1' })],
    [ev({ id: 'reset:1' })],
  ];
  const chat = chatStore('srv1', 'sess');
  expect(chat.use.getState().eventsRevision).toBe(0);
  chat.retain();
  await tick();
  let revision = chat.use.getState().eventsRevision;
  expect(revision).toBeGreaterThan(0);
  const source = created[0];
  source.trigger('message', JSON.stringify(ev({ id: 'queued-a', text: 'primeira fila' })));
  source.trigger('message', JSON.stringify(ev({ id: 'tail:2', kind: 'assistant_msg' })));
  expect(chat.use.getState().eventsRevision).toBe(revision);
  const original = chat.use.getState().events;
  source.trigger('message', JSON.stringify(ev({ id: 'tail:2', kind: 'assistant_msg', text: 'atualizada' })));
  expect(chat.use.getState().eventsRevision).toBeGreaterThan(revision);
  expect(original.at(-1)?.text).toBe('tail:2');
  revision = chat.use.getState().eventsRevision;
  source.trigger('queue_confirmed', JSON.stringify(ev({ id: 'queued-a', queued_confirmed: true })));
  expect(chat.use.getState().eventsRevision).toBeGreaterThan(revision);
  revision = chat.use.getState().eventsRevision;
  source.trigger('message', JSON.stringify(ev({ id: 'queued-owner', text: 'entrega real' })));
  source.trigger('message', JSON.stringify(ev({ id: 'real-owner', text: 'entrega real' })));
  expect(chat.use.getState().eventsRevision).toBeGreaterThan(revision);
  expect(chat.use.getState().events.some(e => e.id === 'queued-owner')).toBe(false);
  revision = chat.use.getState().eventsRevision;
  chat.loadOlder();
  await tick();
  await tick();
  expect(chat.use.getState().eventsRevision).toBeGreaterThan(revision);
  expect(chat.use.getState().events[0].id).toBe('older:1');
  revision = chat.use.getState().eventsRevision;
  source.trigger('message', JSON.stringify(ev({ id: 'queued-b', text: 'segunda fila' })));
  source.trigger('queue', JSON.stringify({ entries: [], removed: ['b'], actions: true }));
  expect(chat.use.getState().eventsRevision).toBeGreaterThan(revision);
  revision = chat.use.getState().eventsRevision;
  source.trigger('message', JSON.stringify(ev({ id: 'queued-c', text: 'terceira fila' })));
  chat.applySteer({ queued_ids: ['queued-c'] });
  expect(chat.use.getState().eventsRevision).toBeGreaterThan(revision);
  revision = chat.use.getState().eventsRevision;
  chat.applySteer({ promoted: true });
  expect(chat.use.getState().eventsRevision).toBeGreaterThan(revision);
  revision = chat.use.getState().eventsRevision;
  source.trigger('reset', '{}');
  await tick();
  expect(chat.use.getState().eventsRevision).toBeGreaterThan(revision);
  expect(chat.use.getState().events.map(e => e.id)).toEqual(['reset:1']);
});

test('o eco do envio atravessa a fila sem sumir e sai com a mensagem real, com a entrada apagada ou preso na fila', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[ev({ id: 'a:1' })]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    const source = created[0];
    const pending = () => chat.use.getState().pending;
    const queue = (entries: { id: string; text: string }[], removed: string[] = []) =>
      source.trigger('queue', JSON.stringify({ entries, removed, actions: true }));
    queue([]);

    // Sessão parada: o eco fica na conversa enquanto a mensagem passa pela fila, e a real o tira.
    chat.use.setState({ pending: [{ id: 'p1', text: 'oi', solid: true }] });
    source.trigger('message', JSON.stringify(ev({ id: 'queued-1', text: 'oi' })));
    expect(pending()).toEqual([{ id: 'p1', text: 'oi', solid: true, entry: 'queued-1' }]);
    queue([{ id: '1', text: 'oi' }]);
    queue([]);
    expect(pending()).toHaveLength(1);
    source.trigger('message', JSON.stringify(ev({ id: 'real:1', text: 'oi' })));
    expect(pending()).toEqual([]);

    // Continua na fila quando o painel aparece: o lugar dela passa a ser o painel.
    chat.use.setState({ pending: [{ id: 'p2', text: 'presa', solid: true }] });
    source.trigger('message', JSON.stringify(ev({ id: 'queued-2', text: 'presa' })));
    queue([{ id: '2', text: 'presa' }]);
    await vi.advanceTimersByTimeAsync(800);
    expect(pending()).toEqual([]);

    // Sessão trabalhando: o eco é a linha do painel até o servidor listar a entrada.
    chat.use.setState({ pending: [{ id: 'p3', text: 'na fila', queue: true }] });
    source.trigger('message', JSON.stringify(ev({ id: 'queued-3', text: 'na fila' })));
    expect(pending()).toHaveLength(1);
    queue([{ id: '2', text: 'presa' }, { id: '3', text: 'na fila' }]);
    expect(pending()).toEqual([]);

    // Um "ok" antigo já listado: a bolha dele não apaga o eco do "ok" enviado depois.
    queue([{ id: '5', text: 'ok' }]);
    chat.use.setState({ pending: [{ id: 'p5', text: 'ok', queue: true, known: ['5'] }] });
    source.trigger('message', JSON.stringify(ev({ id: 'queued-5', text: 'ok' })));
    expect(pending()).toHaveLength(1);
    queue([{ id: '5', text: 'ok' }, { id: '6', text: 'ok' }]);
    expect(pending()).toEqual([]);

    // Entrada apagada noutro aparelho leva o eco junto.
    chat.use.setState({ pending: [{ id: 'p4', text: 'apagada', solid: true }] });
    source.trigger('message', JSON.stringify(ev({ id: 'queued-4', text: 'apagada' })));
    queue([{ id: '2', text: 'presa' }], ['4']);
    expect(pending()).toEqual([]);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('confirmações antigas da fila não publicam atualizações após carregar o histórico', async () => {
  historyResponses = [[...Array.from({ length: 400 }, (_, i) => ev({
    id: `history:${i}`, kind: i % 2 ? 'assistant_msg' : 'user_msg', text: `histórico ${i}`,
  })), ev({ id: 'queued-current', text: 'aguardando confirmação', queued_delivered: true })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const source = created[0];
  const original = chat.use.getState();
  let updates = 0;
  const unsubscribe = chat.use.subscribe(() => { updates++; });
  const replay = () => {
    for (let i = 0; i < 160; i++) {
      source.trigger('queue_confirmed', JSON.stringify(ev({
        id: `queued-old-${i}`, queued_delivered: true, queued_confirmed: true, queued_ts: 1_700_000_000,
      })));
    }
  };
  try {
    replay();
    replay();
    expect(updates).toBe(0);
    expect(chat.use.getState()).toBe(original);
    source.trigger('queue_confirmed', JSON.stringify(ev({ id: 'queued-current', queued_confirmed: true })));
    expect(updates).toBe(1);
    expect(chat.use.getState().events).toHaveLength(400);
    expect(chat.use.getState().events.some(e => e.id === 'queued-current')).toBe(false);
    const confirmed = chat.use.getState();
    source.trigger('queue_confirmed', JSON.stringify(ev({ id: 'queued-current', queued_confirmed: true })));
    replay();
    expect(updates).toBe(1);
    expect(chat.use.getState()).toBe(confirmed);
    source.trigger('message', JSON.stringify(ev({ id: 'history:399', kind: 'assistant_msg', text: 'conteúdo atualizado' })));
    source.trigger('message', JSON.stringify(ev({ id: 'new:1', kind: 'assistant_msg', text: 'mensagem nova' })));
    expect(chat.use.getState().events.slice(-2).map(e => e.text)).toEqual(['conteúdo atualizado', 'mensagem nova']);
    expect(chat.use.getState().events[0]).toBe(original.events[0]);
    expect(original.events).toHaveLength(401);
  } finally {
    unsubscribe();
    chat.release();
  }
});

test('confirmação retira apenas o eco da fila e preserva índices no próximo evento', async () => {
  historyResponses = [[ev({ id: 'queued-a' }), ev({ id: 'real' }), ev({ id: 'queued-b' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('queue_confirmed', JSON.stringify(ev({ id: 'queued-a', queued_confirmed: true })));
  expect(chat.use.getState().events.map(e => e.id)).toEqual(['real', 'queued-b']);
  created[0].trigger('message', JSON.stringify(ev({ id: 'real', text: 'atualizado' })));
  expect(chat.use.getState().events.map(e => e.id)).toEqual(['real', 'queued-b']);
  expect(chat.use.getState().events[0].text).toBe('atualizado');
  created[0].trigger('queue_confirmed', JSON.stringify(ev({ id: 'queued-a', queued_confirmed: true })));
  expect(chat.use.getState().events).toHaveLength(2);
});

test('mods recebem retrato e delta, preservam ordem e limpam no reset', async () => {
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const first = { id: 'first', title: 'first', tree: { type: 'Text', children: ['one'] } };
  const second = { id: 'second', tree: { type: 'Text', children: ['two'] } };
  created[0].trigger('plugin_ui', JSON.stringify({ above: { type: 'Text', children: ['band'] }, panes: [first, second], source: 'surface' }));
  expect(chat.use.getState().pluginUi?.panes.map(p => p.id)).toEqual(['first', 'second']);
  created[0].trigger('plugin_ui_delta', JSON.stringify({ panes: [{ id: 'second', same: true }], source: 'surface', shown_id: 'second' }));
  expect(chat.use.getState().pluginUi?.above).toEqual({ type: 'Text', children: ['band'] });
  expect(chat.use.getState().pluginUi?.panes.map(p => p.id)).toEqual(['second']);
  expect(chat.use.getState().pluginUi?.panes[0].tree).toEqual(second.tree);
  expect(chat.use.getState().pluginUi?.shownId).toBe('second');
  created[0].trigger('plugin_ui_delta', JSON.stringify({ above: null, panes: [] }));
  expect(chat.use.getState().pluginUi?.above).toBeNull();
  expect(chat.use.getState().pluginUi?.panes).toEqual([]);
  created[0].trigger('reset', '');
  expect(chat.use.getState().pluginUi).toBeNull();
  expect(chat.use.getState().pluginUiError).toBeNull();
});

test('delta de mod sem base desta conexão expõe erro, conserva vista e reconecta', async () => {
  vi.useFakeTimers();
  try {
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('plugin_ui', JSON.stringify({ above: { type: 'Text', children: ['saved'] }, panes: [] }));
    const saved = chat.use.getState().pluginUi;
    created[0].fail();
    await vi.advanceTimersByTimeAsync(3000);
    created[1].trigger('plugin_ui_delta', JSON.stringify({ panes: [] }));
    expect(chat.use.getState().pluginUi).toBe(saved);
    expect(chat.use.getState().pluginUiError).toBeTruthy();
    expect(created[1].close).toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(6000);
    expect(created.length).toBeGreaterThanOrEqual(3);
    created.at(-1)!.trigger('plugin_ui', JSON.stringify({ above: null, panes: [] }));
    expect(chat.use.getState().pluginUiError).toBeNull();
    expect(chat.use.getState().pluginUi?.above).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

// Como o servidor escreve a diferença: do primeiro ponto diferente até o fim.
const liveDelta = (base: string, next: string) => {
  let from = 0;
  while (from < base.length && base[from] === next[from]) from++;
  return JSON.stringify({ base: base.length, ops: [[from, base.length - from, next.slice(from)]] });
};

test('texto ao vivo em diferença passa pelas mesmas regras do quadro inteiro', async () => {
  vi.useFakeTimers();
  try {
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    const source = created[0];
    const last: Record<string, string> = {};
    const send = (type: string, payload: unknown) => {
      const next = JSON.stringify(payload);
      if (last[type] === undefined) source.trigger(type, next);
      else source.trigger(`${type}_delta`, liveDelta(last[type], next));
      last[type] = next;
    };
    const preview = (text: string, md = true) => {
      send('preview', { text, md, full: md });
      vi.advanceTimersByTime(50);
      return chat.use.getState();
    };
    source.trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    expect(preview('Olá')).toMatchObject({ preview: 'Olá', previewMd: true });
    expect(preview('Olá, "ação" 😀\n')).toMatchObject({ preview: 'Olá, "ação" 😀\n', previewMd: true });
    // Prefixo da mesma fonte não encolhe a tela, mas segue sendo a base da próxima diferença.
    expect(preview('Olá, "ação"').preview).toBe('Olá, "ação" 😀\n');
    expect(preview('Olá, "ação" 😁 fim').preview).toBe('Olá, "ação" 😁 fim');
    expect(preview('Olá', false)).toMatchObject({ preview: 'Olá', previewMd: false });
    expect(preview('', false).preview).toBe('Olá');
    expect(preview('novo bloco').preview).toBe('novo bloco');

    const tool = (input: Record<string, unknown>) => send('ferramenta', { text: JSON.stringify({ input, nome: 'Bash' }) });
    tool({ command: 'ls' });
    tool({ command: 'ls -la', description: 'lista' });
    expect(chat.use.getState().ferramenta).toEqual({ nome: 'Bash', input: { command: 'ls -la', description: 'lista' } });
    send('pensamento', { text: 'pondero' });
    send('pensamento', { text: 'pondero mais' });
    expect(chat.use.getState().pensamento).toBe('pondero mais');
    send('pensamento', { text: '' });
    vi.advanceTimersByTime(3_000);
    expect(chat.use.getState().pensamento).toBe('');
    expect(created).toHaveLength(1);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test.each(['sem quadro inteiro nesta conexão', 'com base de outro tamanho'])('diferença ao vivo %s conserva o texto, reconecta e recebe o inteiro', async (base) => {
  vi.useFakeTimers();
  try {
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('preview', JSON.stringify({ text: 'mostrado', md: true }));
    if (base === 'sem quadro inteiro nesta conexão') {
      created[0].fail();
      await vi.advanceTimersByTimeAsync(3_000);
    }
    const broken = created.at(-1)!;
    broken.trigger('preview_delta', JSON.stringify({ base: 5, ops: [[2, 0, 'lixo']] }));
    expect(chat.use.getState().preview).toBe('mostrado');
    expect(broken.close).toHaveBeenCalled();
    const before = created.length;
    await vi.advanceTimersByTimeAsync(6_000);
    expect(created).toHaveLength(before + 1);
    created.at(-1)!.trigger('preview', JSON.stringify({ text: 'mostrado e continuado', md: true }));
    vi.advanceTimersByTime(50);
    expect(chat.use.getState().preview).toBe('mostrado e continuado');
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('tela remontada logo em seguida mantém a conexão e não recarrega a conversa', async () => {
  _resetChatsForTests(50);
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  expect(created).toHaveLength(1);
  const loads = historyCalls;
  chat.release();
  chat.retain();
  await tick();
  expect(created).toHaveLength(1);
  expect(created[0].close).not.toHaveBeenCalled();
  expect(historyCalls).toBe(loads);
  chat.release();
  await vi.waitFor(() => expect(created[0].close).toHaveBeenCalled(), { timeout: 5_000 });
});

test('mods são isolados por servidor e ignoram quadros de fonte fechada', async () => {
  const first = chatStore('srv1', 'sess');
  const other = chatStore('srv2', 'sess');
  first.retain();
  other.retain();
  await tick();
  created[0].trigger('plugin_ui', JSON.stringify({ above: { type: 'Text', children: ['first'] }, panes: [] }));
  expect(other.use.getState().pluginUi).toBeNull();
  first.release();
  created[0].trigger('plugin_ui', JSON.stringify({ above: null, panes: [] }));
  expect(first.use.getState().pluginUi?.above).toEqual({ type: 'Text', children: ['first'] });
});

test('saída Codex substitui o retrato, continua após o turno e limpa no reset', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const source = created[0];
  const command = { id: 'exec-a', process_id: '4242', command: 'npm run dev', started_at: 1, background: true };
  source.trigger('state', JSON.stringify({ session: 'sess', state: 'idle', codex_commands: [command] }));
  source.trigger('saida', '{"exec-a":"primeiro","exec-b":"antigo"}');
  source.trigger('saida', '{"exec-a":"segundo"}');
  expect(chat.use.getState().commandOutput).toEqual({ 'exec-a': 'segundo' });
  expect(chat.use.getState().stateEvent?.codex_commands).toEqual([command]);
  source.trigger('saida', '{"exec-a":42}');
  expect(chat.use.getState().commandOutput).toEqual({ 'exec-a': 'segundo' });
  source.trigger('saida', '{}');
  expect(chat.use.getState().commandOutput).toEqual({});
  source.trigger('saida', '{"exec-a":"último"}');
  source.trigger('reset', '{}');
  expect(chat.use.getState().commandOutput).toEqual({});
  expect(chat.use.getState().stateEvent).toBeNull();
  chat.release();
});

test('(b) reset zera tudo e recarrega o history novo', async () => {
  historyResponses = [
    [ev({ id: 'old:1' })],
    [ev({ id: 'new:1' })],
  ];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  expect(chat.use.getState().events[0]?.id).toBe('old:1');

  created[0].trigger('message', JSON.stringify(ev({ id: 'old:2' })), 'old:2');
  expect(chat.use.getState().events).toHaveLength(2);

  created[0].trigger('reset', '{}');
  await tick();
  const s = chat.use.getState();
  expect(s.events).toHaveLength(1);
  expect(s.events[0]?.id).toBe('new:1');
  expect(s.stateEvent).toBeNull();
  expect(s.statusLine).toBeNull();
  expect(s.loading).toBe(false);
  // id do transcript antigo não sobrevive ao reset
  expect(created[0].url).not.toContain('last_event_id=old%3A2');
});

test.each(['claude', 'codex'])('reset do %s apaga a conversa e o eco de /clear antes do histórico responder', async (provider) => {
  historyResponses = [[ev({ id: 'old:1', kind: 'assistant_msg', text: 'Conversa anterior' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const source = created[0];
  source.trigger('state', JSON.stringify({ session: 'sess', provider, state: 'working' }));
  source.trigger('preview', JSON.stringify({ text: 'Prévia anterior', md: true }));
  chat.use.setState({ pending: [{ id: 'clear', text: ' /clear ' }, { id: 'next', text: 'Mensagem aguardando' }] });
  const requests = fetchManual();

  source.trigger('reset', '{}');
  expect(chat.use.getState()).toMatchObject({ events: [], preview: '', stateEvent: null, loading: true,
    pending: [{ id: 'next', text: 'Mensagem aguardando' }] });
  // O índice antigo também sai: o primeiro evento da conversa nova pode reutilizar um ID.
  source.trigger('message', JSON.stringify(ev({ id: 'old:1', text: 'Mensagem nova' })));
  expect(chat.use.getState().events.map((e) => e.text)).toEqual(['Mensagem nova']);
  requests[0].responder(null, { status: 503 });
  await tick();
  expect(chat.use.getState().events.map((e) => e.text)).toEqual(['Mensagem nova']);
  expect(chat.use.getState()).toMatchObject({ loading: true, error: '' });
  chat.release();
});

test.each([
  { tail: [], live: [ev({ id: 'new:1', text: 'Ao vivo' })], texts: ['Ao vivo'] },
  { tail: [ev({ id: 'new:0', text: 'Anterior' })], live: [ev({ id: 'new:1', text: 'Ao vivo' })], texts: ['Anterior', 'Ao vivo'] },
  { tail: [ev({ id: 'new:1', text: 'Versão antiga' })], live: [ev({ id: 'new:1', text: 'Versão atual' }), ev({ id: 'new:2', text: 'Seguinte' })],
    texts: ['Versão atual', 'Seguinte'] },
])('histórico após reset preserva as mensagens SSE: $texts', async ({ tail, live, texts }) => {
  historyResponses = [[ev({ id: 'old:1', text: 'Conversa anterior' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const requests = fetchManual();
  created[0].trigger('reset', '{}');
  for (const message of live) created[0].trigger('message', JSON.stringify(message));
  requests[0].responder(tail);
  await tick();
  expect(chat.use.getState().events.map((e) => e.text)).toEqual(texts);
  expect(chat.use.getState().loading).toBe(false);
  chat.release();
});

test('histórico após reset confirma só a fila correspondente entre os eventos ao vivo', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const requests = fetchManual();
  created[0].trigger('reset', '{}');
  const common = ev({ id: 'common', kind: 'assistant_msg', text: 'Evento comum' });
  for (const message of [common, ev({ id: 'queued-x', text: 'Primeira mensagem' }), ev({ id: 'queued-y', text: 'Outra mensagem' })]) {
    created[0].trigger('message', JSON.stringify(message));
  }
  requests[0].responder([common, ev({ id: 'real', text: 'Primeira mensagem' })]);
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['common', 'real', 'queued-y']);
  chat.release();
});

test.each(['real', 'confirmed', 'removed'])('histórico atrasado e replay não devolvem fila retirada por %s', async (reason) => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const requests = fetchManual();
  const source = created[0];
  source.trigger('reset', '{}');
  const common = ev({ id: 'common', kind: 'assistant_msg' });
  const queued = ev({ id: 'queued-x', text: 'Primeira mensagem' });
  for (const message of [common, queued, ev({ id: 'queued-y', text: 'Outra mensagem' })]) {
    source.trigger('message', JSON.stringify(message));
  }
  if (reason === 'real') source.trigger('message', JSON.stringify(ev({ id: 'real', text: queued.text })));
  else if (reason === 'confirmed') source.trigger('queue_confirmed', JSON.stringify({ ...queued, queued_confirmed: true }));
  else source.trigger('queue', JSON.stringify({ entries: [], removed: ['x'], actions: true }));
  requests[0].responder([common, queued]);
  await tick();
  const ids = reason === 'real' ? ['common', 'queued-y', 'real'] : ['common', 'queued-y'];
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(ids);
  source.trigger('message', JSON.stringify(queued));
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(ids);
  source.trigger('reset', '{}');
  source.trigger('message', JSON.stringify(queued));
  requests[1].responder([]);
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['queued-x']);
  chat.release();
});

test('/clear aceito só retira seu eco quando o servidor confirma a troca de conversa', async () => {
  historyResponses = [[ev({ id: 'old:1', kind: 'assistant_msg', text: 'Conversa anterior' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const requests = fetchManual();
  const sending = chat.send('/clear');
  expect(chat.use.getState().events).toHaveLength(1);
  requests[0].responder(null);
  await sending;
  expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['/clear']);

  created[0].trigger('reset', '{}');
  requests[1].responder([]);
  await tick();
  expect(chat.use.getState().events).toEqual([]);
  expect(chat.use.getState().pending).toEqual([]);
  chat.release();
});

test('comando de barra com a sessão trabalhando fica na conversa até ela repeti-lo, fora do painel "Na fila"', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    const requests = fetchManual();
    const sending = chat.send('/effort xhigh');
    expect(chat.use.getState().pending.map((p) => [p.text, p.queue])).toEqual([['/effort xhigh', undefined]]);
    requests[0].responder({ ok: true });
    await sending;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['/effort xhigh']);
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:1', text: '/effort xhigh' })));
    expect(chat.use.getState().pending).toEqual([]);
    chat.release();
  } finally { vi.useRealTimers(); }
});

test('comando que a conversa não repete (/compact) sai do eco depois de a sessão parar', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    const requests = fetchManual();
    const sending = chat.send('/compact');
    requests[0].responder({ ok: true });
    await sending;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['/compact']);
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'idle' }));
    await vi.advanceTimersByTimeAsync(4_000);
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['/compact']);
    await vi.advanceTimersByTimeAsync(11_000);
    expect(chat.use.getState().pending).toEqual([]);
    chat.release();
  } finally { vi.useRealTimers(); }
});

test('comando de barra no Codex trabalhando vai para o painel "Na fila": lá o servidor o enfileira', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.setIdentity({ provider: 'codex' });
  chat.retain();
  await tick();
  created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
  const requests = fetchManual();
  const sending = chat.send('/review');
  expect(chat.use.getState().pending.map((p) => [p.text, p.queue])).toEqual([['/review', true]]);
  requests[0].responder({ ok: true });
  await sending;
  chat.release();
});

test.each([true, false])('recibo do Codex determina se o envio tem eco, com consumed=%s', async (consumed) => {
  vi.useFakeTimers();
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.setIdentity({ provider: 'codex' });
  chat.retain();
  try {
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    const requests = fetchManual();
    const sending = chat.send('/goal pause', undefined, 'steer');
    expect(requests[0].url).toContain('/api/sessions/sess/steer');
    requests[0].responder(consumed ? { ok: true, consumed: true } : { ok: true });
    await sending;
    expect(chat.use.getState().pending.map((entry) => entry.text)).toEqual(consumed ? [] : ['/goal pause']);
  } finally {
    chat.release();
    vi.useRealTimers();
  }
});

test('/clear com a rede caindo no POST não fica para sempre: sem reset, o eco sai no prazo', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    vi.stubGlobal('fetch', vi.fn(async () => { throw new TypeError('Network request failed'); }));
    await chat.send('/clear').catch(() => undefined);
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['/clear']);
    await vi.advanceTimersByTimeAsync(15_000);
    expect(chat.use.getState().pending).toEqual([]);
    chat.release();
  } finally { vi.useRealTimers(); }
});

test('comando de barra com a rede caindo no POST mantém o eco: o envio pode ter chegado', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    vi.stubGlobal('fetch', vi.fn(async () => { throw new TypeError('Network request failed'); }));
    await chat.send('/compact').catch(() => undefined);
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['/compact']);
    expect(readDraft('srv1', 'sess')?.submission?.status).toBe('unknown');
    await vi.advanceTimersByTimeAsync(15_000);
    expect(chat.use.getState().pending).toEqual([]);
    chat.release();
  } finally { vi.useRealTimers(); }
});

test('(c) preview some quando o assistant_msg real chega', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();

  created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
  created[0].trigger('preview', JSON.stringify({ text: 'pensando…', md: true, full: true }));
  expect(chat.use.getState().preview).toBe('pensando…');

  created[0].trigger('preview', JSON.stringify({ text: 'pensando mais', md: true, full: true }));
  await vi.waitFor(() => expect(chat.use.getState().preview).toBe('pensando mais'), { timeout: 5_000 });

  created[0].trigger(
    'message',
    JSON.stringify(ev({ id: 'm:1', kind: 'assistant_msg', text: 'resposta final' })),
  );
  expect(chat.use.getState().preview).toBe('');
  expect(chat.use.getState().events).toHaveLength(1);
});

test('(c2) preview vazio durante working NÃO apaga a bolha; sair de working apaga após a carência', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);

    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    created[0].trigger('preview', JSON.stringify({ text: 'rascunho' }));
    expect(chat.use.getState().preview).toBe('rascunho');

    // entre ferramentas o extrator manda "" — bolha fica
    created[0].trigger('preview', JSON.stringify({ text: '' }));
    expect(chat.use.getState().preview).toBe('rascunho');

    // fim do turno: a prévia espera o bloco real em vez de piscar
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'idle' }));
    await vi.advanceTimersByTimeAsync(4_000);
    expect(chat.use.getState().preview).toBe('rascunho');
    await vi.advanceTimersByTimeAsync(1_000);
    expect(chat.use.getState().preview).toBe('');

    // turno novo antes da carência vencer cancela a saída
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    created[0].trigger('preview', JSON.stringify({ text: 'outro' }));
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'idle' }));
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    await vi.advanceTimersByTimeAsync(6_000);
    expect(chat.use.getState().preview).toBe('outro');
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('pensamento e ferramenta ao vivo: o bloco real tira de cena; o "" só agenda', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);

    created[0].trigger('pensamento', JSON.stringify({ text: 'pondero' }));
    created[0].trigger('ferramenta', JSON.stringify({ text: JSON.stringify({ nome: 'Bash', input: { command: 'ls' } }) }));
    expect(chat.use.getState().pensamento).toBe('pondero');
    expect(chat.use.getState().ferramenta).toEqual({ nome: 'Bash', input: { command: 'ls' } });

    created[0].trigger('message', JSON.stringify(ev({ id: 't:1', kind: 'thinking', text: 'pondero' })));
    expect(chat.use.getState().pensamento).toBe('');
    created[0].trigger('ferramenta', JSON.stringify({ text: '' }));
    expect(chat.use.getState().ferramenta).not.toBeNull();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(chat.use.getState().ferramenta).toBeNull();
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('aviso de mod vira toast uma vez só, mesmo reposto pela reconexão', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await vi.waitFor(() => expect(created).toHaveLength(1));

  const frame = JSON.stringify({ id: 'ab-1', text: 'Jenkins configurado.', plugin: 'demo', timeoutMs: 9000 });
  created[0].trigger('plugin_toast', frame);
  created[0].trigger('plugin_toast', frame);
  created[0].trigger('plugin_toast', JSON.stringify({ text: 'sem id' }));

  await vi.waitFor(() => expect(toasts.mod).toHaveBeenCalled());
  expect(toasts.mod.mock.calls).toEqual([['Jenkins configurado.', 'demo', 9000]]);
  chat.release();
});

test('pensamento e ferramenta ao vivo saem quando o estado deixa working sem o evento vazio', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);

    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    created[0].trigger('pensamento', JSON.stringify({ text: 'pondero' }));
    created[0].trigger('ferramenta', JSON.stringify({ text: JSON.stringify({ nome: 'Bash', input: {} }) }));
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'idle' }));
    expect(chat.use.getState().pensamento).toBe('pondero');
    await vi.advanceTimersByTimeAsync(3_000);
    expect(chat.use.getState().pensamento).toBe('');
    expect(chat.use.getState().ferramenta).toBeNull();
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('virada para working vista ao vivo marca o começo do turno; aberta no meio, não', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
  expect(chat.use.getState().turnSeen).toBeNull();
  created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'idle' }));
  created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
  expect(chat.use.getState().turnSeen).toEqual(expect.any(Number));
});

test('replay idêntico conserva referências; metadados e conteúdo novos ainda substituem', async () => {
  historyResponses = [[ev({ id: 'a:1', kind: 'assistant_msg', text: 'igual', cache_read: 10 })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const original = chat.use.getState();
  const listener = vi.fn();
  const unsubscribe = chat.use.subscribe(listener);
  try {
    created[0].trigger('message', JSON.stringify(original.events[0]));
    expect(chat.use.getState()).toBe(original);
    expect(listener).not.toHaveBeenCalled();
    created[0].trigger('message', JSON.stringify({ ...original.events[0], cache_read: 20 }));
    expect(chat.use.getState().events[0].cache_read).toBe(20);
    expect(chat.use.getState().eventsRevision).toBeGreaterThan(original.eventsRevision);
    created[0].trigger('message', JSON.stringify(ev({ id: 'a:1', kind: 'assistant_msg', text: 'cresceu' })));
    expect(chat.use.getState().events[0].text).toBe('cresceu');
    expect(chat.use.getState().events[0]).not.toHaveProperty('cache_read');
    expect(original.events[0]).toMatchObject({ text: 'igual', cache_read: 10 });
  } finally {
    unsubscribe();
  }
});

test.each([
  ev({ id: 'tool', kind: 'tool_use', tool_input: { command: 'ls', options: { paths: ['src'] } } }),
  ev({ id: 'result', kind: 'tool_result', result: 'ok', patch: [{ old_start: 1, new_start: 1, lines: ['+linha'] }] }),
])('replay estruturado idêntico conserva referências e revisão: $kind', async (event) => {
  historyResponses = [[event]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const original = chat.use.getState();
  const listener = vi.fn();
  const unsubscribe = chat.use.subscribe(listener);
  try {
    created[0].trigger('message', JSON.stringify(event));
    expect(chat.use.getState()).toBe(original);
    expect(listener).not.toHaveBeenCalled();
    const changed = event.kind === 'tool_use'
      ? { ...event, tool_input: { command: 'ls', options: { paths: ['other'] } } }
      : { ...event, patch: [{ old_start: 1, new_start: 1, lines: ['+outra linha'] }] };
    created[0].trigger('message', JSON.stringify(changed));
    expect(chat.use.getState().events[0]).toEqual(changed);
    expect(chat.use.getState().eventsRevision).toBeGreaterThan(original.eventsRevision);
    const removed = ev({ id: event.id, kind: event.kind });
    created[0].trigger('message', JSON.stringify(removed));
    expect(chat.use.getState().events[0]).toEqual(removed);
    expect(original.events[0]).toEqual(event);
  } finally {
    unsubscribe();
  }
});

test('(d) message duplicado (mesmo id) não entra; conteúdo novo substitui', async () => {
  historyResponses = [[ev({ id: 'a:1', text: 'v1' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();

  // replay do SSE re-emitindo o MESMO id com texto diferente -> substitui, não duplica
  created[0].trigger('message', JSON.stringify(ev({ id: 'a:1', text: 'v2' })));
  let events = chat.use.getState().events;
  expect(events).toHaveLength(1);
  expect(events[0]?.text).toBe('v2');

  created[0].trigger('message', JSON.stringify(ev({ id: 'a:1', text: 'v3' })));
  events = chat.use.getState().events;
  expect(events).toHaveLength(1);
  expect(events[0]?.text).toBe('v3');
});

test('state atualiza statusLine; release fecha o stream', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();

  created[0].trigger(
    'state',
    JSON.stringify({ session: 'sess', state: 'working', status_line: '🤖 modelo' }),
  );
  expect(chat.use.getState().statusLine).toBe('🤖 modelo');

  chat.release();
  expect(created[0].close).toHaveBeenCalled();
});

test('aviso do Codex acompanha o estado sem virar pergunta', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working', codex_buffering: true }));
  expect(chat.use.getState().stateEvent?.codex_buffering).toBe(true);
  expect(chat.use.getState().stateEvent?.state).toBe('working');
  expect(chat.use.getState().askOpen).toBe(false);
  created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working', codex_buffering: false }));
  expect(chat.use.getState().stateEvent?.codex_buffering).toBe(false);
  chat.release();
});

function historyUrl(input: RequestInfo | URL): string {
  return input instanceof Request ? input.url : String(input);
}

test('servidor sem o cursor: loadOlder cai no histórico inteiro e costura pela tela', async () => {
  historyResponses = [
    [ev({ id: 't:5' }), ev({ id: 't:6' })],
    [ev({ id: 't:1' }), ev({ id: 't:2' }), ev({ id: 't:5' })],
  ];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  expect(chat.use.getState().events).toHaveLength(2);

  chat.loadOlder();
  await tick();
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['t:1', 't:2', 't:5', 't:6']);
  expect(chat.use.getState().olderFailed).toBe('');
});

test('servidor sem o cursor e histórico sem costura marca unjoinable', async () => {
  historyResponses = [[ev({ id: 't:5' }), ev({ id: 't:6' })], [ev({ id: 'outro:9' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();

  chat.loadOlder();
  await tick();
  await tick();
  expect(chat.use.getState().olderFailed).toBe('unjoinable');
});

test('loadOlder pede a página antes do primeiro evento e para no começo da conversa', async () => {
  historyResponses = [[ev({ id: 't:5' }), ev({ id: 't:6' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const pages: URL[] = [];
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const url = new URL(historyUrl(input));
    pages.push(url);
    return pageResponse(pages.length === 1 ? [ev({ id: 't:3' }), ev({ id: 't:4' })] : []);
  }));

  chat.loadOlder();
  expect(chat.use.getState().olderLoading).toBe(true);
  await tick();
  await tick();
  expect(pages[0].searchParams.get('before')).toBe('t:5');
  expect(pages[0].searchParams.get('limit')).toBe('100');
  expect(pages[0].searchParams.get('work')).toBe('summary');
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['t:3', 't:4', 't:5', 't:6']);
  expect(chat.use.getState().olderLoading).toBe(false);

  // Página menor que a pedida é o começo da conversa: o topo não pede mais nada.
  chat.loadOlder();
  await tick();
  expect(pages).toHaveLength(1);
});

test('trecho resumido busca as chamadas uma vez, e a falha pode ser tentada de novo', async () => {
  historyResponses = [[ev({ id: 't:5' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const summary: ChatEvent = { id: 't:1', kind: 'work', work: {
    to: 't:3', thoughts: 0, read: 0, searched: 0, edited: 0, created: 0, ran: 2, other: 0, failures: 0, memories: 0 } };
  const asked: URLSearchParams[] = [];
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const query = new URL(historyUrl(input)).searchParams;
    if (!query.has('work_from')) return new Response(null, { status: 204 });
    asked.push(query);
    if (asked.length === 1) return new Response('{}', { status: 500 });
    const ids = asked.length === 2 ? ['t:1', 't:2'] : ['t:2', 't:3'];
    return new Response(JSON.stringify(ids.map((id) => ev({ id }))), { status: 200, headers: { 'x-hangar-history-page': 'work' } });
  }));
  const detail = () => Object.values(chat.use.getState().workDetails)[0];

  chat.loadWork(summary);
  chat.loadWork(summary);
  expect(detail().state).toBe('loading');
  await vi.waitFor(() => expect(detail().state).toBe('failed'), { timeout: 5_000 });
  expect(asked).toHaveLength(1);

  chat.loadWork(summary);
  await vi.waitFor(() => expect(detail().state).toBe('ready'), { timeout: 5_000 });
  expect([asked[1].get('work_from'), asked[1].get('work_to')]).toEqual(['t:1', 't:3']);
  chat.loadWork(summary);
  expect(detail().state).toBe('ready');
  expect(asked).toHaveLength(2);

  // A parte seguinte começa no último item recebido e não o repete.
  chat.loadWork(summary, true);
  await vi.waitFor(() => expect(detail().state).toBe('ready'), { timeout: 5_000 });
  expect(asked[2].get('work_from')).toBe('t:2');
  expect(detail().events.map((e) => e.id)).toEqual(['t:1', 't:2', 't:3']);
  // A conversa não muda: o detalhe é só da linha aberta.
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['t:5']);

  chat.resetConversation();
  expect(chat.use.getState().workDetails).toEqual({});
});

describe('cauda sem a saída das ferramentas', () => {
  const said = ev({ id: 't:1' });
  const cutUse = ev({ id: 't:2', kind: 'tool_use', text: null, tool_use_id: 'c', tool_name: 'Bash', tool_input: { command: 'ls' } });
  const cutResult = ev({ id: 't:3', kind: 'tool_result', text: null, tool_use_id: 'c', result: null, lite: { result_lines: 2 } });
  const wholeResult: ChatEvent = { ...cutResult, result: 'a\nb', lite: undefined };
  const last = ev({ id: 't:4', kind: 'assistant_msg' });
  const cutTail = [said, cutUse, cutResult, last];
  const page = (body: unknown, headers = {}) => new Response(JSON.stringify(body), { status: 200, headers });
  const wholeCall = () => page([cutUse, wholeResult], { 'x-hangar-history-page': 'work' });

  // Cada pedido cai em quem o teste escolheu: o detalhe, a leitura curta ou a cauda.
  const serve = (answers: { detail?: () => Response | Promise<Response>; tail: () => Response | Promise<Response>; opening?: () => Response }) => {
    const asked: URLSearchParams[] = [];
    vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
      const query = new URL(historyUrl(input)).searchParams;
      if (!query.has('limit')) return new Response(null, { status: 204 });
      asked.push(query);
      if (query.has('work_from')) return answers.detail!();
      return query.get('limit') === '40' && answers.opening ? answers.opening() : answers.tail();
    }));
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    return { chat, state: chat.use.getState, asked, details: () => asked.filter((query) => query.has('work_from')) };
  };
  const loaded = (state: () => { loading: boolean }) => vi.waitFor(() => expect(state().loading).toBe(false), { timeout: 5_000 });

  test('a abertura, a leitura curta e a volta pedem a cauda cortada', async () => {
    _resetChatsForTests(0, 40);
    const { chat, state, asked } = serve({ opening: () => page(cutTail), tail: () => page(cutTail) });
    await loaded(state);
    const opened = asked.length;
    expect(asked.map((query) => query.get('limit'))).toEqual(expect.arrayContaining(['40', '400']));
    chat.setForeground(false);
    chat.setForeground(true);
    await vi.waitFor(() => expect(asked.length).toBeGreaterThan(opened), { timeout: 5_000 });
    expect(asked.every((query) => query.get('lite') === '1')).toBe(true);
    chat.release();
  });

  test('servidor antigo manda tudo inteiro e a conversa segue como era', async () => {
    const { chat, state, details } = serve({ tail: () => page([said, cutUse, wholeResult, last]) });
    await loaded(state);
    expect(state().events.map((event) => event.id)).toEqual(['t:1', 't:2', 't:3', 't:4']);
    expect(state().events[2].result).toBe('a\nb');
    expect(details()).toHaveLength(0);
    chat.release();
  });

  test('a chamada aberta é buscada uma vez e trocada pelo id, sem recriar o resto', async () => {
    const { chat, state, details } = serve({ tail: () => page(cutTail), detail: wholeCall });
    await loaded(state);
    const before = state().events;
    chat.loadCall(before[1]);
    chat.loadCall(before[1]);
    expect(state().callLoads).toEqual({ 't:2': 'loading' });
    await vi.waitFor(() => expect(state().callLoads).toEqual({}), { timeout: 5_000 });
    expect(details().map((query) => [query.get('work_from'), query.get('work_to')])).toEqual([['t:2', 't:2']]);
    const after = state().events;
    expect(after[2]).toMatchObject({ id: 't:3', result: 'a\nb' });
    expect(after[2].lite).toBeFalsy();
    for (const i of [0, 1, 3]) expect(after[i], after[i].id).toBe(before[i]);
    chat.release();
  });

  test('a falha fica na linha, e tentar de novo traz a chamada', async () => {
    // Erro, resposta sem a chamada pedida e resposta sem o resultado dela.
    const partial = [[], [wholeResult], [cutUse]].map((events) => () => page(events, { 'x-hangar-history-page': 'work' }));
    const answers = [() => new Response('{}', { status: 500 }), ...partial, wholeCall];
    const { chat, state, details } = serve({ tail: () => page(cutTail), detail: () => answers.shift()!() });
    await loaded(state);
    const before = state().events;
    for (const tries of [1, 2, 3, 4]) {
      chat.loadCall(before[1]);
      await vi.waitFor(() => expect(state().callLoads).toEqual({ 't:2': 'failed' }), { timeout: 5_000 });
      expect(details()).toHaveLength(tries);
      expect(state().events).toBe(before);
    }
    chat.loadCall(before[1]);
    await vi.waitFor(() => expect(state().callLoads).toEqual({}), { timeout: 5_000 });
    expect(state().events[2].result).toBe('a\nb');
    chat.release();
  });

  test('chamada que saiu da conversa com a folha aberta vira falha, sem pedir de novo sozinha', async () => {
    const { chat, state } = serve({ tail: () => page(cutTail), detail: () => page([{ ...cutUse, id: 'x:1', tool_use_id: 'x' }], { 'x-hangar-history-page': 'work' }) });
    await loaded(state);
    const before = state().events;
    chat.loadCall(ev({ id: 'x:1', kind: 'tool_use', tool_use_id: 'x', lite: {} }));
    await vi.waitFor(() => expect(state().callLoads).toEqual({ 'x:1': 'failed' }), { timeout: 5_000 });
    expect(state().events).toBe(before);
    chat.release();
  });

  test('a cauda da volta não corta o que já está inteiro', async () => {
    let tail = cutTail;
    const { chat, state } = serve({ tail: () => page(tail), detail: wholeCall });
    await loaded(state);
    chat.loadCall(state().events[1]);
    await vi.waitFor(() => expect(state().events[2].result).toBe('a\nb'), { timeout: 5_000 });
    const whole = state().events[2];
    tail = [...cutTail, ev({ id: 't:5' })];
    chat.setForeground(false);
    chat.setForeground(true);
    await vi.waitFor(() => expect(state().events.at(-1)?.id).toBe('t:5'), { timeout: 5_000 });
    expect(state().events[2]).toBe(whole);
    expect(state().events.map((event) => event.id)).toEqual(['t:1', 't:2', 't:3', 't:4', 't:5']);
    chat.release();
  });

  test('a chamada aberta com só o fim na tela continua inteira quando a cauda chega', async () => {
    _resetChatsForTests(0, 40);
    const tail = Promise.withResolvers<Response>();
    const { chat, state } = serve({ opening: () => page(cutTail), tail: () => tail.promise, detail: wholeCall });
    await vi.waitFor(() => expect(state().opening).toHaveLength(4), { timeout: 5_000 });
    chat.loadCall(state().opening[1]);
    await vi.waitFor(() => expect(state().opening[2].result).toBe('a\nb'), { timeout: 5_000 });
    expect(state().events).toEqual([]);
    tail.resolve(page(cutTail));
    await loaded(state);
    expect(state().events[2].result).toBe('a\nb');
    chat.release();
  });

  test('a troca no meio da leitura da volta não faz o evento passar por recém-chegado', async () => {
    const back = Promise.withResolvers<Response>();
    let returning = false;
    const { chat, state, asked } = serve({ tail: () => (returning ? back.promise : page(cutTail)), detail: wholeCall });
    await loaded(state);
    returning = true;
    const tails = asked.length;
    chat.setForeground(false);
    chat.setForeground(true);
    await vi.waitFor(() => expect(asked.length).toBeGreaterThan(tails), { timeout: 5_000 });
    chat.loadCall(state().events[1]);
    await vi.waitFor(() => expect(state().events[2].result).toBe('a\nb'), { timeout: 5_000 });
    // A conversa recomeçou no servidor: nada do que estava na tela vale mais, nem a chamada trocada.
    back.resolve(page([ev({ id: 'n:1' })]));
    await vi.waitFor(() => expect(state().events.map((event) => event.id)).toContain('n:1'), { timeout: 5_000 });
    expect(state().events.map((event) => event.id)).not.toContain('t:3');
    chat.release();
  });
});

test('evento que saiu do transcript (409) cai no histórico inteiro', async () => {
  historyResponses = [[ev({ id: 't:5' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    if (new URL(historyUrl(input)).searchParams.has('before')) {
      return new Response(JSON.stringify({ detail: { code: 'history_cursor_missing', params: {}, msg: 'x' } }), { status: 409 });
    }
    return new Response(JSON.stringify([ev({ id: 't:1' }), ev({ id: 't:5' })]), { status: 200 });
  }));

  chat.loadOlder();
  await tick();
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['t:1', 't:5']);
  expect(chat.use.getState().olderFailed).toBe('');
});

const abortError = () => Object.assign(new Error('abort'), { name: 'AbortError' });
const pageResponse = (events: ChatEvent[]) =>
  new Response(JSON.stringify(events), { status: 200, headers: { 'x-hangar-history-page': 'before' } });

test('página cortada pelo fundo é pedida de novo quando o app volta', async () => {
  historyResponses = [[ev({ id: 't:5' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  let first = true;
  vi.stubGlobal('fetch', vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
    if (!new URL(historyUrl(input)).searchParams.has('before')) return Promise.resolve(new Response(null, { status: 304 }));
    if (!first) return Promise.resolve(pageResponse([ev({ id: 't:1' })]));
    first = false;
    // Página que só termina quando alguém a cancela, como um fetch em voo.
    return new Promise<Response>((_, reject) => init?.signal?.addEventListener('abort', () => reject(abortError())));
  }));

  chat.loadOlder();
  await tick();
  chat.setForeground(false);
  await tick();
  expect(chat.use.getState().olderFailed).toBe('');
  expect(chat.use.getState().olderLoading).toBe(false);

  chat.setForeground(true);
  await tick();
  await tick();
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['t:1', 't:5']);
});

test('página que estoura o teto vira "tocar pra tentar", não espera a volta do fundo', async () => {
  historyResponses = [[ev({ id: 't:5' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  // O fetch do React Native rejeita o teto do AbortSignal.timeout como AbortError.
  vi.stubGlobal('fetch', vi.fn(async () => { throw abortError(); }));

  chat.loadOlder();
  await tick();
  expect(chat.use.getState().olderFailed).toBe('failed');
  expect(chat.use.getState().olderLoading).toBe(false);
});

test('página vazia depois de uma falha tira o "tocar pra tentar"', async () => {
  historyResponses = [[ev({ id: 't:5' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  let fail = true;
  vi.stubGlobal('fetch', vi.fn(async () => {
    if (fail) {
      fail = false;
      return new Response('{}', { status: 500 });
    }
    return pageResponse([]);
  }));

  chat.loadOlder();
  await tick();
  await tick();
  expect(chat.use.getState().olderFailed).toBe('failed');
  chat.loadOlder();
  await tick();
  await tick();
  expect(chat.use.getState().olderFailed).toBe('');
});

test('página que chega com a cauda em voo não fica depois dela quando a cauda troca a lista', async () => {
  historyResponses = [[ev({ id: 'e5' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  let releaseTail: (r: Response) => void = () => {};
  vi.stubGlobal('fetch', vi.fn((input: RequestInfo | URL) => {
    if (new URL(historyUrl(input)).searchParams.has('before')) return Promise.resolve(pageResponse([ev({ id: 'e1' })]));
    return new Promise<Response>((resolve) => { releaseTail = resolve; });
  }));

  chat.retry();
  chat.loadOlder();
  await tick();
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['e1', 'e5']);

  // A cauda nova não emenda com a tela: ela vira a lista, e a página antiga não sobra no fim.
  releaseTail(new Response(JSON.stringify([ev({ id: 'e9' })]), { status: 200 }));
  await tick();
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['e9']);
});

test('a bolha da fila no começo da tela não vira cursor: o servidor não a conhece', async () => {
  historyResponses = [[ev({ id: 'queued-velha', text: 'desistiu' }), ev({ id: 't:5' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const pages: URL[] = [];
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    pages.push(new URL(historyUrl(input)));
    return pageResponse([]);
  }));

  chat.loadOlder();
  await tick();
  await tick();
  expect(pages[0].searchParams.get('before')).toBe('t:5');
});

test('cauda vazia libera o topo para pedir páginas de novo', async () => {
  historyResponses = [[ev({ id: 't:5' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const pages: URL[] = [];
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    const url = new URL(historyUrl(input));
    if (url.searchParams.has('before')) {
      pages.push(url);
      return pageResponse([]);
    }
    return new Response('[]', { status: 200 });
  }));

  chat.loadOlder();
  await tick();
  await tick();
  expect(pages).toHaveLength(1);

  // Conversa zerada no servidor: a lista esvazia e o "já chegou ao começo" da conversa velha não vale mais.
  chat.retry();
  await tick();
  await tick();
  expect(chat.use.getState().events).toEqual([]);
  created[0].trigger('message', JSON.stringify(ev({ id: 't:9' })));
  chat.loadOlder();
  await tick();
  await tick();
  expect(pages.map((u) => u.searchParams.get('before'))).toEqual(['t:5', 't:9']);
});

test('página só com o que a tela já tem cai no histórico inteiro', async () => {
  historyResponses = [[ev({ id: 't:5' }), ev({ id: 't:6' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  vi.stubGlobal('fetch', vi.fn(async (input: RequestInfo | URL) => {
    if (new URL(historyUrl(input)).searchParams.has('before')) return pageResponse([ev({ id: 't:6' })]);
    return new Response(JSON.stringify([ev({ id: 't:1' }), ev({ id: 't:5' }), ev({ id: 't:6' })]), { status: 200 });
  }));

  chat.loadOlder();
  await tick();
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['t:1', 't:5', 't:6']);
});

test('(e) user_msg da fila (queued-) sai quando o real chega com o mesmo texto', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();

  // cp-send enfileira: backend emite o sintético ANTES do transcript gravar o real
  created[0].trigger(
    'message',
    JSON.stringify(ev({ id: 'queued-42', text: 'oi tudo bem' })),
  );
  expect(chat.use.getState().events).toHaveLength(1);

  // prompt real commitado, texto igual: a bolha sintética é substituída pela real
  created[0].trigger('message', JSON.stringify(ev({ id: 'a:9', text: 'oi tudo bem' })));
  const events = chat.use.getState().events;
  expect(events).toHaveLength(1);
  expect(events[0]?.id).toBe('a:9');
});

test.each([
  { queue: ['Vamos fazer', 'Vamos fazer hoje'], real: 'Vamos fazer hoje', remaining: 'queued-0' },
  { queue: ['Vamos fazer', 'Vamos fazer hoje'], real: 'Vamos fazer hoje agora', remaining: 'queued-0' },
  { queue: ['Vamos fazer', 'Vamos fazer hoje — 📎 imagem: /tmp/foto.png'], real: 'Vamos fazer hoje', remaining: 'queued-0' },
  { queue: ['igual', 'igual'], real: 'igual', remaining: 'queued-1' },
])('dedup preserva dono e especificidade: $real / $queue', async ({ queue, real, remaining }) => {
  historyResponses = [queue.map((text, i) => ev({ id: `queued-${i}`, text }))];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('message', JSON.stringify(ev({ id: 'real', text: real })));
  expect(chat.use.getState().events.map(e => e.id)).toEqual([remaining, 'real']);
});

test('sintético respeita fila mais específica antes de considerar a cobertura pelo real', async () => {
  historyResponses = [[ev({ id: 'real', text: 'Vamos fazer hoje agora' }),
    ev({ id: 'queued-specific', text: 'Vamos fazer hoje' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('message', JSON.stringify(ev({ id: 'queued-short', text: 'Vamos fazer' })));
  created[0].trigger('message', JSON.stringify(ev({ id: 'queued-exact', text: 'Vamos fazer hoje agora' })));
  expect(chat.use.getState().events.map(e => e.id)).toEqual(['real', 'queued-specific', 'queued-short']);
});

test('índices de candidatos acompanham substituição de texto e kind sem mudar desempate por posição', async () => {
  historyResponses = [[ev({ id: 'queued-first', text: 'texto antigo' }),
    ev({ id: 'queued-second', text: 'texto igual' }), ev({ id: 'real', text: 'texto conhecido' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const source = created[0];
  source.trigger('message', JSON.stringify(ev({ id: 'queued-first', text: 'texto igual' })));
  source.trigger('message', JSON.stringify(ev({ id: 'confirmed', text: 'texto igual' })));
  expect(chat.use.getState().events.map(e => e.id)).toEqual(['queued-second', 'real', 'confirmed']);
  // O texto real indexado cobre o sintético, até a linha deixar de ser user_msg.
  source.trigger('message', JSON.stringify(ev({ id: 'queued-specific', text: 'texto conhecido' })));
  expect(chat.use.getState().events.some(e => e.id === 'queued-specific')).toBe(false);
  source.trigger('message', JSON.stringify(ev({ id: 'real', kind: 'assistant_msg', text: 'texto conhecido' })));
  source.trigger('message', JSON.stringify(ev({ id: 'queued-specific', text: 'texto conhecido' })));
  expect(chat.use.getState().events.at(-1)?.id).toBe('queued-specific');
  source.trigger('message', JSON.stringify(ev({ id: 'real', text: 'texto conhecido com sufixo' })));
  source.trigger('message', JSON.stringify(ev({ id: 'queued-short', text: 'texto conhecido' })));
  expect(chat.use.getState().events.some(e => e.id === 'queued-short')).toBe(false);
});

test.each([false, true, 'identical'] as const)('real já conhecido: %s — remover a fila dona preserva os vizinhos no replay SSE', async (known) => {
  const before = ev({ id: 'a:1', kind: 'assistant_msg', text: 'antes' });
  const neighbor = ev({ id: 'a:2', kind: 'assistant_msg', text: 'vizinho' });
  const otherQueue = ev({ id: 'queued-other', text: 'outra mensagem' });
  const real = ev({ id: 'a:3', text: 'mensagem confirmada' });
  historyResponses = [[before, ev({ id: 'queued-owner', text: real.text }), neighbor, otherQueue,
    ...(known ? [{ ...real, text: known === 'identical' ? real.text : 'texto parcial' }] : [])]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();

  created[0].trigger('message', JSON.stringify(real));
  expect(chat.use.getState().events).toEqual([before, neighbor, otherQueue, real]);

  const updatedNeighbor = { ...neighbor, text: 'vizinho atualizado' };
  created[0].trigger('message', JSON.stringify(updatedNeighbor));
  expect(chat.use.getState().events).toEqual([before, updatedNeighbor, otherQueue, real]);
  created[0].trigger('message', JSON.stringify(otherQueue));
  created[0].trigger('message', JSON.stringify(before));
  created[0].trigger('message', JSON.stringify(real));
  expect(chat.use.getState().events).toEqual([before, updatedNeighbor, otherQueue, real]);
  chat.release();
});

test('(f) filaCount conta só queued-* (o eco em voo não é fila) e zera quando o real chega', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const origFetch = global.fetch;
  // send() usa sendInput -> fetch POST; stub pra sucesso
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{}', { status: 200 })));
  const p = chat.send('oi tudo bem');
  // eco local já entrou
  expect(chat.use.getState().pending).toHaveLength(1);
  // Sem estado ainda: o eco nasce atenuado, mas o POST em voo não acende o chip.
  expect(chat.use.getState().pending[0].solid).toBe(false);
  expect(filaCount(chat.use.getState(), 'kimi')).toBe(0);
  expect(filaCount(chat.use.getState(), 'claude')).toBe(0);
  // sintético queued-* chega com mesmo texto -> pending reconciliado, queued entra
  // restaura fetch falso de history pra não quebrar o SSE trigger, mas mantém send mock
  // o trigger não depende de fetch, só do store
  created[0].trigger('message', JSON.stringify(ev({ id: 'queued-1', text: 'oi tudo bem' })));
  await tick();
  expect(chat.use.getState().pending).toHaveLength(0);
  expect(filaCount(chat.use.getState(), 'kimi')).toBe(1);
  // render queued translúcido: events contém queued-*
  expect(chat.use.getState().events.some((e) => e.id.startsWith('queued-'))).toBe(true);
  // real chega -> queued sai, fila zera
  created[0].trigger('message', JSON.stringify(ev({ id: 'a:10', text: 'oi tudo bem' })));
  await tick();
  expect(filaCount(chat.use.getState(), 'kimi')).toBe(0);
  expect(chat.use.getState().events.some((e) => e.id.startsWith('queued-'))).toBe(false);
  await p;
  vi.stubGlobal('fetch', origFetch as never);
});

test('evento queue alimenta o painel e o reset o limpa', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'a', text: 'oi', ts: 1 }], actions: true }));
  expect(chat.use.getState().queuePanel?.entries.map((e) => e.id)).toEqual(['a']);
  created[0].trigger('reset', '{}');
  expect(chat.use.getState().queuePanel).toBeNull();
});

test('a apagada noutro aparelho tira a bolha daqui', async () => {
  historyResponses = [[ev({ id: 'queued-a', text: 'oi', queued_delivered: false }), ev({ id: 'queued-b', text: 'tchau', queued_delivered: false })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'b', text: 'tchau', ts: 2 }], actions: true, removed: ['a'] }));
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['queued-b']);
  expect(chat.use.getState().queuePanel?.entries.map((e) => e.id)).toEqual(['b']);
});

test('conexão aberta sem o evento queue volta o painel às bolhas', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'a', text: 'oi', ts: 1 }], actions: true }));
    created[0].trigger('open', '{}');
    await vi.advanceTimersByTimeAsync(5_000);
    expect(chat.use.getState().queuePanel?.entries.map((e) => e.id)).toEqual(['a']);
    // Reconectou e o retrato veio sem `queue` (a sessão voltou ao Python).
    created[0].fail();
    await vi.advanceTimersByTimeAsync(3_000);
    created[1].trigger('open', '{}');
    await vi.advanceTimersByTimeAsync(5_000);
    expect(chat.use.getState().queuePanel).toBeNull();
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('editar guarda o rascunho uma vez e cancelar o devolve', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'a', text: 'oi', ts: 1 }, { id: 'b', text: 'tchau', ts: 2 }], actions: true }));
  expect(chat.startQueueEdit('a', 'meu rascunho')).toBe('oi');
  expect(chat.startQueueEdit('b', 'oi mudado')).toBe('tchau');
  expect(chat.use.getState().queueEdit).toMatchObject({ entryId: 'b', savedDraft: 'meu rascunho' });
  chat.cancelQueueEdit();
  // Sem texto de saída, o Composer devolve o rascunho guardado.
  expect(chat.use.getState().queueEdit).toBeNull();
  expect(chat.use.getState().queueEditExit).toBeNull();
});

test('ações da fila vão ao servidor da conversa; Atualizar igual só sai da edição e apagar tira a bolha', async () => {
  historyResponses = [[ev({ id: 'queued-a', text: 'primeira', queued_delivered: false })]];
  const chat = chatStore('srv2', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'a', text: 'primeira', ts: 1 }, { id: 'b', text: 'segunda', ts: 2 }], actions: true }));
  const calls: { url: string; method?: string; body?: unknown }[] = [];
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
    calls.push({ url: String(url), method: init?.method, body: init?.body ? JSON.parse(init.body as string) : undefined });
    return new Response('{"ok":true,"steered":true}', { status: 200 });
  }));

  chat.startQueueEdit('a', 'rascunho');
  await chat.submitQueueEdit(' primeira ');
  expect(calls).toHaveLength(0);
  expect(chat.use.getState().queueEdit).toBeNull();
  expect(chat.use.getState().queueEditExit).toBeNull();

  chat.startQueueEdit('a', 'rascunho');
  await chat.submitQueueEdit('primeira mudada');
  expect(chat.use.getState().queueEdit).toBeNull();
  expect(chat.use.getState().queueEditExit).toBeNull();
  await chat.moveQueued('a', 1);
  await chat.moveQueued('a', -1); // já é a primeira: nada a pedir
  await chat.steerQueued('b');
  await chat.removeQueued('a');
  expect(calls.map((c) => [c.method, c.url.replace('http://10.0.0.2:8765', ''), c.body])).toEqual([
    ['PATCH', '/api/sessions/sess/queue/a', { text: 'primeira mudada' }],
    ['POST', '/api/sessions/sess/queue/reorder', { id: 'a', before_id: null }],
    ['POST', '/api/sessions/sess/queue/b/steer', undefined],
    ['DELETE', '/api/sessions/sess/queue/a?only_waiting=true', undefined],
  ]);
  expect(chat.use.getState().events.some((e) => e.id === 'queued-a')).toBe(false);
  expect(chat.use.getState().queueBusy).toBe(false);
});

test('descartar usa ID cru e servidor da rota, espera ACK e recompõe o índice sem tirar vizinhos', async () => {
  configureApi({ getBaseUrl: () => 'http://10.0.0.2:8765', getToken: () => 'tok2', onUnauthorized: () => {},
    origin: null, createEventSource: fakeCreateEventSource as never });
  historyResponses = [[ev({ id: 'queued-raw/id', text: 'incerta', queued_delivered: true }),
    ev({ id: 'raw/id', text: 'real' }), ev({ id: 'queued-b', text: 'outra' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const requests = fetchManual();
  const discard = chat.discardQueued('raw/id');
  expect(requests).toHaveLength(1);
  expect(requests[0].url).toBe('http://10.0.0.1:8765/api/sessions/sess/queue/raw%2Fid');
  expect(requests[0].init?.method).toBe('DELETE');
  expect(new Headers(requests[0].init?.headers).get('Authorization')).toBe('Bearer tok');
  expect(chat.use.getState().queueBusy).toBe(true);
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['queued-raw/id', 'raw/id', 'queued-b']);
  expect(await chat.discardQueued('b')).toBeNull();
  expect(requests).toHaveLength(1);
  requests[0].responder({ ok: true });
  expect(await discard).toBeNull();
  expect(chat.use.getState().queueBusy).toBe(false);
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['raw/id', 'queued-b']);
  created[0].trigger('message', JSON.stringify(ev({ id: 'queued-b', text: 'outra atualizada' })));
  created[0].trigger('message', JSON.stringify(ev({ id: 'raw/id', text: 'real atualizado' })));
  expect(chat.use.getState().events.map((e) => [e.id, e.text])).toEqual([
    ['raw/id', 'real atualizado'], ['queued-b', 'outra atualizada'],
  ]);
});

test('descarte recusado conserva a bolha e mostra a causa; nova tentativa só sai no sucesso', async () => {
  historyResponses = [[ev({ id: 'queued-a', text: 'perdida', desistiu: true })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"detail":"entrega ainda em análise"}', { status: 409 })));
  expect(await chat.discardQueued('a')).toBe('entrega ainda em análise');
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['queued-a']);
  expect(chat.use.getState().queueError).toBe('entrega ainda em análise');
  expect(chat.use.getState().queueBusy).toBe(false);
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"ok":true}', { status: 200 })));
  expect(await chat.discardQueued('a')).toBeNull();
  expect(chat.use.getState().events).toEqual([]);
  expect(chat.use.getState().queueError).toBeNull();
});

test('descarte com servidor removido mostra erro e não chama o servidor ativo', async () => {
  const chat = chatStore('sumiu', 'sess');
  const lost = ev({ id: 'queued-a', desistiu: true });
  chat.use.setState({ events: [lost] });
  const requests = fetchManual();
  expect(await chat.discardQueued('a')).toBe(m.chat_servidor_removido());
  expect(requests).toHaveLength(0);
  expect(chat.use.getState().events).toEqual([lost]);
  expect(chat.use.getState().queueError).toBe(m.chat_servidor_removido());
  expect(chat.use.getState().queueBusy).toBe(false);
});

test('descarte retorna a própria causa formatada mesmo se outro aviso substituir queueError antes do retorno', async () => {
  const chat = chatStore('srv1', 'sess');
  const lost = ev({ id: 'queued-a', desistiu: true });
  chat.use.setState({ events: [lost] });
  vi.stubGlobal('fetch', vi.fn(async () => new Response(
    JSON.stringify({ detail: { code: 'queue_entry_gone', params: {}, msg: 'x' } }), { status: 409 })));
  const unsubscribe = chat.use.subscribe((state, previous) => {
    if (previous.queueBusy && !state.queueBusy) chat.use.setState({ queueError: 'other-action' });
  });
  try {
    expect(await chat.discardQueued('a')).toBe(m.queue_entry_gone());
    expect(chat.use.getState().queueError).toBe('other-action');
    expect(chat.use.getState().events).toEqual([lost]);
    expect(chat.use.getState().queueBusy).toBe(false);
  } finally {
    unsubscribe();
  }
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"detail":"next-error"}', { status: 409 })));
  expect(await chat.discardQueued('a')).toBe('next-error');
  expect(chat.use.getState().queueError).toBe('next-error');
  expect(chat.use.getState().events).toEqual([lost]);
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{"ok":true}', { status: 200 })));
  expect(await chat.discardQueued('a')).toBeNull();
  expect(chat.use.getState().queueError).toBeNull();
  expect(chat.use.getState().events).toEqual([]);
});

test('editar a mensagem da fila e apagar o nome do modelo tira a referência dele, e a citação fica', async () => {
  const quote = { kind: 'quote', source: 'ev', before: '', after: '', text: 'trecho', comment: '' } as const;
  const model = { kind: 'model', provider: 'claude', model: 'opus', label: 'Opus 5', account: '', accountLabel: '', token: 'Opus 5', comment: '' } as const;
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'a', text: composeWithContextRefs([quote, model], 'peça ao Opus 5'), ts: 1 }], actions: true }));
  const sent: string[] = [];
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: RequestInit) => {
    sent.push(JSON.parse(init!.body as string).text);
    return new Response('{"ok":true}', { status: 200 });
  }));
  chat.startQueueEdit('a', '');
  await chat.submitQueueEdit('peça ao Opus 5 agora');
  chat.startQueueEdit('a', '');
  await chat.submitQueueEdit('peça a alguém');
  expect(sent).toEqual([composeWithContextRefs([quote, model], 'peça ao Opus 5 agora'), composeWithContextRefs([quote], 'peça a alguém')]);
});

test('recusa da fila vira aviso traduzido uma vez e a edição da que saiu fecha', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'a', text: 'oi', ts: 1 }], actions: true }));
  vi.stubGlobal('fetch', vi.fn(async () => new Response(
    JSON.stringify({ detail: { code: 'queue_entry_gone', params: {}, msg: 'x' } }), { status: 409 })));
  chat.startQueueEdit('a', '');
  await chat.submitQueueEdit('oi de novo');
  // Fechada aqui, o Composer não vê a saída pelo painel e não avisa de novo.
  expect(chat.use.getState().queueEdit).toBeNull();
  // Rascunho guardado vazio: o texto editado fica no campo, não some.
  expect(chat.use.getState().queueEditExit).toBe('oi de novo');
  expect(chat.use.getState().queueError).toBe(m.queue_entry_gone());
  expect(chat.use.getState().queueBusy).toBe(false);
  // Com rascunho guardado, é ele que volta.
  created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'a', text: 'oi', ts: 1 }], actions: true }));
  chat.startQueueEdit('a', 'meu rascunho');
  expect(chat.use.getState().queueEditExit).toBeNull();
  await chat.submitQueueEdit('oi mudado');
  expect(chat.use.getState().queueEditExit).toBe('meu rascunho');
});

test('filaCount só conta o Kimi: Claude e Codex usam o painel', () => {
  const state = { events: [ev({ id: 'queued-1', text: 'oi', queued_delivered: false })], pending: [] };
  expect(filaCount(state, 'kimi')).toBe(1);
  expect(filaCount(state, 'claude')).toBe(0);
  expect(filaCount(state, 'codex')).toBe(0);
});

test('onerror fecha e reconecta com backoff crescente', async () => {
  vi.useFakeTimers();
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'chat-teste' });
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0); // loadHistory + connectSSE

    expect(created).toHaveLength(1);
    created[0].fail(); // erro real: fecha
    expect(registrar).toHaveBeenCalledWith(expect.objectContaining({ evento: 'sse.retentativa', espera_ms: 3000 }), 'http://10.0.0.1:8765');
    expect(created[0].close).toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(3_000); // primeiro backoff
    expect(created).toHaveLength(2);

    created[1].fail();
    await vi.advanceTimersByTimeAsync(6_000); // backoff dobrou
    expect(created).toHaveLength(3);

    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test.each([
  { type: 'timeout' }, { type: 'close' }, { type: 'error' },
  { type: 'error', xhrStatus: 408 }, { type: 'error', xhrStatus: 429 },
  { type: 'error', xhrStatus: 503 },
])('fonte fechada por $type/$xhrStatus recupera uma vez sem marcar recusa', async (error) => {
  vi.useFakeTimers();
  try {
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    const source = created[0];
    source.readyState = 2;
    source.fail(error);
    expect(chat.use.getState().sseRecusado).toBe(false);
    await vi.advanceTimersByTimeAsync(1_000);
    source.fail(error); // repetição atrasada não desloca o timer nem duplica a reconexão.
    await vi.advanceTimersByTimeAsync(2_000);
    expect(created).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(created).toHaveLength(2);
    expect(source.close).toHaveBeenCalledTimes(1);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test.each([400, 401, 403, 404, 405, 410])('HTTP %i mantém recusa visível até retry manual', async (xhrStatus) => {
  vi.useFakeTimers();
  try {
    historyResponses = [[ev({ id: 'recusa:1', text: 'conversa preservada' })]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    const source = created[0];
    source.fail({ type: 'error', xhrStatus });
    expect(chat.use.getState().sseRecusado).toBe(true);
    expect(chat.use.getState().events[0].text).toBe('conversa preservada');
    await vi.advanceTimersByTimeAsync(60_000);
    expect(created).toHaveLength(1);
    chat.retry();
    expect(chat.use.getState().sseRecusado).toBe(false);
    expect(created).toHaveLength(2);
    source.fail({ type: 'error', xhrStatus });
    expect(chat.use.getState().sseRecusado).toBe(false);
    expect(created[1].close).not.toHaveBeenCalled();
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('reabrir a tela depois de uma recusa tenta o stream de novo', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[ev({ id: 'reaberta:1' })]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].fail({ type: 'error', xhrStatus: 404 });
    expect(chat.use.getState().sseRecusado).toBe(true);
    chat.release();
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().sseRecusado).toBe(false);
    expect(created).toHaveLength(2);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('loadOlder abortado por reset não marca failed (B4)', async () => {
  historyResponses = [[ev({ id: 'a:1' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  expect(chat.use.getState().olderFailed).toBe('');
  // forçar o próximo getHistory a rejeitar com AbortError (reset aborta o signal)
  const abortErr = Object.assign(new Error('abort'), { name: 'AbortError' });
  vi.stubGlobal(
    'fetch',
    vi.fn(() => Promise.reject(abortErr)),
  );
  chat.loadOlder();
  // simula o reset que aborta o histAbort enquanto loadOlder está em voo
  created[0].trigger('reset', '{}');
  await tick();
  expect(chat.use.getState().olderFailed).toBe('');
});

test('onopen reseta backoff para 3s (B5)', async () => {
  vi.useFakeTimers();
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(created).toHaveLength(1);
    created[0].fail();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(created).toHaveLength(2);
    created[1].fail();
    await vi.advanceTimersByTimeAsync(6_000);
    expect(created).toHaveLength(3);
    // conexão 3 abre com sucesso → onopen reseta delay
    created[2].trigger('open', '{}');
    // próxima queda deve usar 3s de novo, não 12s
    created[2].fail();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(created).toHaveLength(4);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('ask_question via SSE abre o stepper', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const payload = { questions: [{ header: 'H', question: 'Q?', multiSelect: false, options: [{ label: 'A', description: 'desc' }] }] };
  created[0].trigger('ask_question', JSON.stringify(payload));
  await tick();
  const s = chat.use.getState();
  expect(s.askOpen).toBe(true);
  expect(s.askPayload?.questions).toHaveLength(1);
});

test('pergunta Codex mantém identidade na reconexão e fecha na resolução', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const payload = { provider: 'codex', request_id: 1, questions: [
    { id: 'choice', header: 'H', question: 'Q?', multiSelect: false, options: [{ label: 'A' }] },
  ] };
  created[0].trigger('ask_question', JSON.stringify(payload));
  const original = chat.use.getState().askPayload;
  chat.closeAsk();
  created[0].trigger('ask_question', JSON.stringify(payload));
  expect(chat.use.getState().askOpen).toBe(false);
  expect(chat.use.getState().askPayload).toBe(original);
  created[0].trigger('ask_question', JSON.stringify({ ...payload, request_id: 2 }));
  expect(chat.use.getState().askOpen).toBe(true);
  expect(chat.use.getState().askPayload?.request_id).toBe(2);
  created[0].trigger('ask_question', 'null');
  expect(chat.use.getState().askOpen).toBe(false);
  expect(chat.use.getState().askPayload).toBeNull();
});

test.each(['codex', undefined])('interaction_id distingue formulários idênticos na reconexão (%s)', async (provider) => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const first = { provider, request_id: 0, interaction_id: 'form-a', questions: [
    { id: 'choice', header: 'H', question: 'Q?', multiSelect: false, options: [{ label: 'A' }] },
  ] };
  created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'awaiting_input', interaction_id: 'approval-a', question: 'Permitir?', options: ['Sim'] }));
  created[0].trigger('ask_question', JSON.stringify(first));
  const original = chat.use.getState().askPayload;
  chat.closeAsk();
  created[0].trigger('ask_question', JSON.stringify(first));
  expect(chat.use.getState().askPayload).toBe(original);
  expect(chat.use.getState().askOpen).toBe(false);
  const second = { ...first, interaction_id: 'form-b' };
  created[0].trigger('ask_question', JSON.stringify(second));
  expect(chat.use.getState().askOpen).toBe(true);
  expect(chat.use.getState().askPayload).toEqual(second);
  expect(chat.use.getState().askPayload?.questions).toEqual(original?.questions);
  created[0].trigger('ask_question', 'null');
  expect(chat.use.getState().askOpen).toBe(false);
  expect(chat.use.getState().stateEvent?.interaction_id).toBe('approval-a');
});

test('tokens de prévia seguidos viram um setState por quadro, com o primeiro na hora', async () => {
  vi.useFakeTimers();
  _resetChatsForTests(0, 0, true);
  try {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    created[0].trigger('state', JSON.stringify({ session: 'sess', state: 'working' }));
    await vi.advanceTimersByTimeAsync(100);
    const vistos: string[] = [];
    const unsub = chat.use.subscribe((s, prev) => { if (s.preview !== prev.preview) vistos.push(s.preview); });
    created[0].trigger('preview', JSON.stringify({ text: 'a' }));
    expect(vistos).toEqual(['a']);
    created[0].trigger('preview', JSON.stringify({ text: 'ab' }));
    created[0].trigger('preview', JSON.stringify({ text: 'abc' }));
    expect(vistos).toEqual(['a']);
    await vi.advanceTimersByTimeAsync(50);
    expect(vistos).toEqual(['a', 'abc']);
    // O bloco real apaga também o que ainda esperava o quadro.
    created[0].trigger('preview', JSON.stringify({ text: 'abcd' }));
    created[0].trigger('message', JSON.stringify(ev({ id: 'm:9', kind: 'assistant_msg', text: 'fim' })));
    await vi.advanceTimersByTimeAsync(200);
    expect(chat.use.getState().preview).toBe('');
    unsub();
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('preview md flag espelha no store', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  created[0].trigger('preview', JSON.stringify({ text: 'a', md: true }));
  await tick();
  expect(chat.use.getState().previewMd).toBe(true);
  expect(chat.use.getState().preview).toBe('a');
});

test('closeAsk marca askPiDismissed', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const payload = { questions: [{ header: 'H', question: 'Q?', multiSelect: false, options: [{ label: 'A', description: '' }] }] };
  chat.openAsk(payload as never, 't1');
  expect(chat.use.getState().askPiId).toBe('t1');
  expect(chat.use.getState().askOpen).toBe(true);
  chat.closeAsk();
  const s = chat.use.getState();
  expect(s.askOpen).toBe(false);
  expect(s.askPiDismissed).toBe('t1');
  // A pergunta segue pendente: o tool_result que a encerra ainda acha o ID e tira a pílula.
  expect(s.askPiId).toBe('t1');
  expect(s.askPayload).toBe(payload);
});

test('reabrir a pergunta fechada volta a mesma, e a resposta que chega depois a tira de vez', async () => {
  historyResponses = [[]];
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  await tick();
  const payload = { questions: [{ header: 'H', question: 'Q?', multiSelect: false, options: [{ label: 'A', description: '' }] }] };
  chat.openAsk(payload as never, 't1');
  chat.closeAsk();
  chat.reopenAsk();
  expect(chat.use.getState().askOpen).toBe(true);
  expect(chat.use.getState().askPayload).toBe(payload);
  expect(chat.use.getState().askPiId).toBe('t1');
  chat.closeAsk();
  chat.markAskDismissed();
  expect(chat.use.getState().askPayload).toBeNull();
  expect(chat.use.getState().askPiId).toBeNull();
  chat.reopenAsk();
  expect(chat.use.getState().askOpen).toBe(false);
});

async function tick(): Promise<void> {
  await new Promise((r) => setTimeout(r, 0));
}

describe('send vai ao servidor da conversa', () => {
  test('sessão de mesmo nome em outra máquina: POST sai para o servidor do store, não para o ativo', async () => {
    const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) => new Response('{}', { status: 200 }));
    vi.stubGlobal('fetch', fetchMock);
    await chatStore('srv2', 'sess').send('oi');
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('http://10.0.0.2:8765/api/sessions/sess/input');
    expect((init?.headers as Record<string, string>).Authorization).toBe('Bearer tok2');
  });

  test('servidor removido: erro visível e nenhum POST cai no ativo', async () => {
    const fetchMock = vi.fn(async () => new Response('{}', { status: 200 }));
    vi.stubGlobal('fetch', fetchMock);
    const chat = chatStore('sumiu', 'sess');
    await expect(chat.send('oi')).rejects.toThrow();
    expect(fetchMock).not.toHaveBeenCalled();
    expect(chat.use.getState().pending).toHaveLength(0);
  });

  test('rede cai com o POST em voo: erro de envio incerto e nenhuma segunda tentativa', async () => {
    servidores.lista.push({ id: 'srv3', label: 'tres', baseUrl: 'http://10.0.0.3:8765', token: 'tok3' });
    const fetchMock = vi.fn(async () => { throw new TypeError('Network request failed'); });
    vi.stubGlobal('fetch', fetchMock);
    const chat = chatStore('srv3', 'sess');
    const err = await chat.send('oi').catch((e: unknown) => e);
    expect(err).toBeInstanceOf(Error);
    expect(err).not.toBeInstanceOf(TypeError);
    expect((err as Error).message).not.toBe('Network request failed');
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(chat.use.getState().pending).toHaveLength(1);
    expect(readDraft('srv3', 'sess')?.submission?.status).toBe('unknown');
  });

  test('recusa HTTP continua como erro com status', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => new Response('{"detail":"x"}', { status: 404 })));
    const err = await chatStore('srv1', 'sess').send('oi').catch((e: unknown) => e);
    expect((err as { status?: number }).status).toBe(404);
  });

  const coded503 = (code: string) => new Response(JSON.stringify({ detail: { code, params: {}, msg: 'x' } }), { status: 503 });

  test('503 com código devolve o texto como recusado', async () => {
    const fetchMock = vi.fn(async () => coded503('runtime_unhealthy'));
    vi.stubGlobal('fetch', fetchMock);
    const chat = chatStore('srv1', 'sess');
    await expect(chat.send('oi')).rejects.toMatchObject({ status: 503, code: 'runtime_unhealthy' });
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'oi', submission: { status: 'rejected' } });
    expect(chat.use.getState().pending).toEqual([]);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  test('503 server_starting devolve o texto como recusado, dito em frase e sem o código cru', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => new Response('{"detail":"server_starting"}', { status: 503 })));
    const chat = chatStore('srv1', 'sess');
    const err = await chat.send('oi').catch((e: unknown) => e);
    expect(err).toMatchObject({ status: 503, code: 'server_starting', message: m.chat_envio_servidor_subindo() });
    expect((err as Error).message).not.toContain('server_starting');
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'oi', submission: { status: 'rejected' } });
    expect(chat.use.getState().pending).toEqual([]);
  });

  test('503 runtime_reply_lost continua incerto', async () => {
    const fetchMock = vi.fn(async () => coded503('runtime_reply_lost'));
    vi.stubGlobal('fetch', fetchMock);
    const chat = chatStore('srv1', 'sess');
    await expect(chat.send('oi')).rejects.toMatchObject({ status: 503, code: 'runtime_reply_lost' });
    expect(readDraft('srv1', 'sess')?.submission?.status).toBe('unknown');
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['oi']);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  test('503 sem corpo continua incerto', async () => {
    const fetchMock = vi.fn(async () => new Response(null, { status: 503 }));
    vi.stubGlobal('fetch', fetchMock);
    const chat = chatStore('srv1', 'sess');
    await expect(chat.send('oi')).rejects.toMatchObject({ status: 503 });
    expect(readDraft('srv1', 'sess')?.submission?.status).toBe('unknown');
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['oi']);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  test('503 com código no modo Jev devolve o texto como recusado', async () => {
    const fetchMock = vi.fn(async (_url: string) => coded503('runtime_unhealthy'));
    vi.stubGlobal('fetch', fetchMock);
    const chat = chatStore('srv1', 'sess');
    await expect(chat.send('usar azul', undefined, { kind: 'jev', task: 'criar tela', message: 'usar azul' }))
      .rejects.toMatchObject({ status: 503, code: 'runtime_unhealthy' });
    expect(String(fetchMock.mock.calls[0]?.[0])).toBe('http://10.0.0.1:8765/api/sessions/sess/input');
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'usar azul', submission: { status: 'rejected' } });
    expect(chat.use.getState().pending).toEqual([]);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  test('503 com código no /steer continua incerto', async () => {
    const fetchMock = vi.fn(async (_url: string) => coded503('runtime_unhealthy'));
    vi.stubGlobal('fetch', fetchMock);
    const chat = chatStore('srv1', 'sess');
    await expect(chat.send('usar azul', undefined, { kind: 'direct', terminalClaude: false })).rejects.toMatchObject({ status: 503 });
    expect(String(fetchMock.mock.calls[0]?.[0])).toBe('http://10.0.0.1:8765/api/sessions/sess/steer');
    expect(readDraft('srv1', 'sess')?.submission?.status).toBe('unknown');
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['usar azul']);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});

type Pedido = {
  url: string;
  init?: RequestInit;
  responder: (body: ChatEvent[] | { ok: boolean; consumed?: boolean } | null, opts?: { status?: number; etag?: string; cursor?: string }) => void;
};

// fetch que só responde quando o teste manda: permite resposta atrasada chegar fora de ordem.
function fetchManual(): Pedido[] {
  const pedidos: Pedido[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn((url: string, init?: RequestInit) => new Promise<Response>((res) => {
      pedidos.push({
        url: String(url),
        init,
        responder: (body, { status = 200, etag, cursor } = {}) => {
          const headers = new Headers();
          if (etag) headers.set('ETag', etag);
          if (cursor) headers.set('x-hangar-history-cursor', cursor);
          res(new Response(body === null ? null : JSON.stringify(body), { status, headers }));
        },
      });
    })),
  );
  return pedidos;
}

test('ACK antigo preserva edição nova, snapshot e eco sobrevivem ao release', async () => {
  const pedidos = fetchManual();
  const chat = chatStore('srv1', 'sess');
  chat.retain();
  pedidos[0].responder([]);
  await tick();
  const first = chat.send('antiga');
  expect(JSON.parse(disk.values.get('draft.v1:srv1::sess')!).submission).toMatchObject({ text: 'antiga', status: 'sending' });
  chat.release();
  expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['antiga']);
  chat.retain();
  pedidos[2].responder([]);
  await tick();
  const current = readDraft('srv1', 'sess')!;
  writeDraft('srv1', 'sess', { ...current, text: 'nova', revision: current.revision + 1 });
  pedidos[1].responder(null);
  await first;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'nova', submission: null });
  expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['antiga']);
  chat.release();
});

test('disco indisponível impede POST e mantém texto; recusa conserva snapshot sem pisar na edição', async () => {
  const chat = chatStore('srv1', 'sess');
  writeDraft('srv1', 'sess', { version: 1, text: 'antiga', revision: 4, transcript: '/t', attachments: [], submission: null });
  const requests = fetchManual();
  disk.fail = true;
  await expect(chat.send('antiga')).rejects.toThrow();
  expect(requests).toHaveLength(0);
  expect(chat.use.getState().pending).toHaveLength(0);
  disk.fail = false;
  const sending = chat.send('antiga');
  const current = readDraft('srv1', 'sess')!;
  writeDraft('srv1', 'sess', { ...current, text: 'nova', revision: 5 });
  const rejected = expect(sending).rejects.toMatchObject({ status: 404 });
  requests[0].responder(null, { status: 404 });
  await rejected;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'nova', revision: 5,
    submission: { text: 'antiga', draftRevision: 4, status: 'rejected' } });
  expect(chat.use.getState().pending).toHaveLength(0);
});

test('reabertura só lê; reenvio explícito faz um POST e recusa toque concorrente', async () => {
  writeDraft('srv1', 'sess', { version: 1, text: 'oi', revision: 1, transcript: '/t', attachments: [],
    submission: { text: 'oi', draftRevision: 1, status: 'sending' } });
  historyResponses = [[ev({ id: 'old:1', text: 'oi' })]];
  const chat = chatStore('srv1', 'sess');
  chat.retain(); await tick();
  expect(historyCalls).toBe(1);
  expect(readDraft('srv1', 'sess')?.submission?.status).toBe('unknown');
  chat.use.setState({ pending: [{ id: 'pending-old', text: 'oi' }] });
  const requests = fetchManual();
  const sending = chat.send('oi');
  expect(requests).toHaveLength(1);
  expect(isSubmitting('srv1', 'sess')).toBe(true);
  await expect(chat.send('oi')).rejects.toThrow();
  expect(requests).toHaveLength(1);
  expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['oi']);
  requests[0].responder(null);
  await sending;
  expect(isSubmitting('srv1', 'sess')).toBe(false);
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: '', submission: null });
  chat.release();
});

test('snapshot incerto com outra edição exige recuperação sem fazer POST', async () => {
  writeDraft('srv1', 'sess', { version: 1, text: 'outro', revision: 2, transcript: '/t', attachments: [],
    submission: { text: 'oi', draftRevision: 1, status: 'unknown' } });
  const requests = fetchManual();
  await expect(chatStore('srv1', 'sess').send('outro')).rejects.toThrow(m.composer_submission_recover_first());
  expect(requests).toHaveLength(0);
  expect(isSubmitting('srv1', 'sess')).toBe(false);
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'outro', submission: { text: 'oi', status: 'unknown' } });
});

test('envio com letras que falha com o campo já mexido guarda as letras para o Recuperar', async () => {
  writeDraft('srv1', 'sess', { version: 1, text: '1A 2B', revision: 1, transcript: null, attachments: [], submission: null });
  const entry = { message: 'm1', picks: new Map([[1, 'A'], [2, 'B']]) };
  useLetteredPicks.setState({ 'srv1::sess': entry });
  await expect(submitConversationDraft('srv1', 'sess', '1A 2B', async () => {
    const typedAfter = readDraft('srv1', 'sess')!;
    writeDraft('srv1', 'sess', { ...typedAfter, text: 'outro', revision: typedAfter.revision + 1 });
    throw new Error('caiu');
  })).rejects.toThrow('caiu');
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'outro', submission: { text: '1A 2B', status: 'unknown' } });
  expect(useLetteredPicks.getState()['srv1::sess']).toBeUndefined();
  recoverLetteredPicks('srv1', 'sess', '1A 2B');
  expect(useLetteredPicks.getState()['srv1::sess']).toBe(entry);
});

test('falha parcial de broadcast conserva detalhe por destino e snapshot incerto', async () => {
  await expect(submitConversationDraft('srv1', 'sess', 'oi', async () => {
    throw new Error('chegou em a; não chegou em b');
  })).rejects.toThrow('chegou em a; não chegou em b');
  expect(readDraft('srv1', 'sess')?.submission?.status).toBe('unknown');
  expect(isSubmitting('srv1', 'sess')).toBe(false);
});

test('envio entregue do campo solta o ditado inserido: o áudio que sobe depois não pega carona no rascunho vazio', async () => {
  writeDraft('srv1', 'sess', { version: 1, text: 'ditado', revision: 1, transcript: null, attachments: [], submission: null, dictationId: 'd1' });
  const requests = fetchManual();
  const sending = chatStore('srv1', 'sess').send('ditado');
  requests[0].responder(null);
  await sending;
  expect(readDraft('srv1', 'sess')?.dictationId).toBeUndefined();
  expect(attachDictationPath('srv1', 'sess', 'd1', '/up/sess/ditado.wav')).toBe(false);
  expect(readDraft('srv1', 'sess')?.recordings ?? []).toEqual([]);
});

test('envio recusado devolve o texto e o ditado continua dele', async () => {
  writeDraft('srv1', 'sess', { version: 1, text: 'ditado', revision: 1, transcript: null, attachments: [], submission: null, dictationId: 'd1' });
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ detail: 'não' }), { status: 422 })));
  await expect(chatStore('srv1', 'sess').send('ditado')).rejects.toThrow();
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'ditado', dictationId: 'd1' });
});

test('envio esvazia o campo na hora; ACK só tira o snapshot e conserva o texto digitado de novo', async () => {
  writeDraft('srv1', 'sess', { version: 1, text: 'oi', revision: 1, transcript: null, attachments: [], submission: null });
  const requests = fetchManual();
  const sending = chatStore('srv1', 'sess').send('oi');
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: '', revision: 2, submission: { text: 'oi', draftRevision: 1 } });
  writeDraft('srv1', 'sess', { ...readDraft('srv1', 'sess')!, text: 'oi', transcript: '/first', revision: 3 });
  requests[0].responder(null);
  await sending;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'oi', revision: 3, transcript: '/first', submission: null });
});

test('recusa devolve texto e áudios ao campo vazio; com texto novo conserva o novo e o snapshot', async () => {
  const recording = { id: 'voice-1', serverPath: '/uploaded/voice.m4a' };
  writeDraft('srv1', 'sess', { version: 1, text: 'ditado', revision: 7, transcript: '/first',
    recordings: [recording], attachments: [], submission: null });
  const requests = fetchManual();
  const sending = expect(chatStore('srv1', 'sess').send('ditado', 7)).rejects.toMatchObject({ status: 400 });
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: '', recordings: [] });
  requests[0].responder(null, { status: 400 });
  await sending;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'ditado', recordings: [recording],
    submission: { text: 'ditado', status: 'rejected' } });

  writeDraft('srv1', 'sess', { version: 1, text: 'outro', revision: 9, transcript: '/first', attachments: [], submission: null });
  const later = expect(chatStore('srv1', 'sess').send('outro', 9)).rejects.toMatchObject({ status: 400 });
  writeDraft('srv1', 'sess', { ...readDraft('srv1', 'sess')!, text: 'digitado depois', revision: 11 });
  requests[1].responder(null, { status: 400 });
  await later;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'digitado depois', revision: 11,
    submission: { text: 'outro', status: 'rejected' } });
});

test('os trechos dos ditados saem do campo com o texto enviado e voltam com a recusa', async () => {
  const spans = { text: 'ditado', list: [{ id: 'voice-1', start: 0, end: 6, typed: [], joined: false }] };
  const dictations = [{ id: 'voice-1', number: 1, raw: 'cru', applied: 'prosa', versions: { cru: 'cru', prosa: 'ditado' } }];
  writeDraft('srv1', 'sess', { version: 1, text: 'ditado', revision: 7, transcript: '/first', spans, dictations,
    recordings: [{ id: 'voice-1', serverPath: '/uploaded/voice.m4a' }], attachments: [], submission: null });
  const requests = fetchManual();
  const sending = expect(chatStore('srv1', 'sess').send('ditado', 7)).rejects.toMatchObject({ status: 400 });
  // O mesmo texto digitado de novo não herda o ditado que já foi.
  expect(readDraft('srv1', 'sess')?.spans).toBeUndefined();
  expect(readDraft('srv1', 'sess')?.dictations).toBeUndefined();
  requests[0].responder(null, { status: 400 });
  await sending;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'ditado', spans, dictations });
});

test('áudio que termina de subir durante ou depois de um envio recusado volta com o ditado dele', async () => {
  const segment = (id: string, start: number, end: number, joined: boolean) => ({ id, start, end, typed: [], joined });
  const dictation = (id: string, number: number, text: string) => ({ id, number, raw: '', applied: 'cru', versions: { cru: text } });
  writeDraft('srv1', 'sess', { version: 1, text: 'um dois', revision: 7, transcript: '/first', dictationId: 'voice-2',
    spans: { text: 'um dois', list: [segment('voice-1', 0, 2, false), segment('voice-2', 3, 7, true)] },
    dictations: [dictation('voice-1', 1, 'um'), dictation('voice-2', 2, 'dois')], attachments: [], submission: null });
  const requests = fetchManual();
  const sending = expect(chatStore('srv1', 'sess').send('um dois', 7)).rejects.toMatchObject({ status: 400 });
  attachDictationPath('srv1', 'sess', 'voice-1', '/uploaded/one.wav');
  expect(readDraft('srv1', 'sess')?.recordings ?? []).toEqual([]);
  requests[0].responder(null, { status: 400 });
  await sending;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'um dois', recordings: [{ id: 'voice-1', serverPath: '/uploaded/one.wav' }] });
  expect(attachDictationPath('srv1', 'sess', 'voice-2', '/uploaded/two.wav')).toBe(true);
  expect(readDraft('srv1', 'sess')?.recordings?.map((r) => r.id)).toEqual(['voice-1', 'voice-2']);
});

test('recusa com texto novo devolve os áudios enviados sem duplicar os novos', async () => {
  const sent = { id: 'voice-1', serverPath: '/uploaded/voice.m4a' };
  const added = { id: 'voice-2', serverPath: '/uploaded/new.m4a' };
  writeDraft('srv1', 'sess', { version: 1, text: 'ditado', revision: 7, transcript: '/first',
    recordings: [sent], attachments: [], submission: null });
  const requests = fetchManual();
  const sending = expect(chatStore('srv1', 'sess').send('ditado', 7)).rejects.toMatchObject({ status: 400 });
  writeDraft('srv1', 'sess', { ...readDraft('srv1', 'sess')!, text: 'novo', revision: 9, recordings: [added] });
  requests[0].responder(null, { status: 400 });
  await sending;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'novo', recordings: [sent, added] });
});

test('recusa não devolve o texto ao campo que foi editado e apagado durante o envio', async () => {
  writeDraft('srv1', 'sess', { version: 1, text: 'antigo', revision: 7, transcript: '/first', attachments: [], submission: null });
  const requests = fetchManual();
  const sending = expect(chatStore('srv1', 'sess').send('antigo', 7)).rejects.toMatchObject({ status: 400 });
  writeDraft('srv1', 'sess', { ...readDraft('srv1', 'sess')!, text: '', revision: 10 });
  requests[0].responder(null, { status: 400 });
  await sending;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: '', revision: 10,
    submission: { text: 'antigo', status: 'rejected' } });
});

test('envio retira já os chips de áudio enviados e conserva os ditados depois', async () => {
  const recording = { id: 'voice-1', serverPath: '/uploaded/voice.m4a' };
  writeDraft('srv1', 'sess', { version: 1, text: 'ditado', revision: 7, transcript: '/first',
    recordings: [recording], attachments: [], submission: null });
  const requests = fetchManual();
  const sending = chatStore('srv1', 'sess').send('ditado', 7);
  expect(readDraft('srv1', 'sess')?.recordings).toEqual([]);
  const later = { id: 'voice-2', serverPath: '/uploaded/new.m4a' };
  writeDraft('srv1', 'sess', { ...readDraft('srv1', 'sess')!, text: 'novo', revision: 9, recordings: [later] });
  requests[0].responder(null);
  await sending;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'novo', recordings: [later], submission: null });
});

test.each([null, 400, 503])('citação sem rascunho conserva edição nova durante envio com status %s', async (status) => {
  const text = 'Mensagem com citação';
  const requests = fetchManual();
  const sending = chatStore('srv1', 'sess').send(text, 8);
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: '', revision: 9,
    submission: { text, draftRevision: 8 } });
  writeDraft('srv1', 'sess', { ...readDraft('srv1', 'sess')!, text: 'Próxima mensagem', revision: 10 });
  const result = status === null ? sending : expect(sending).rejects.toMatchObject({ status });
  requests[0].responder(null, status === null ? undefined : { status });
  await result;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'Próxima mensagem', revision: 10,
    submission: status === null ? null : { text, draftRevision: 8, status: status === 400 ? 'rejected' : 'unknown' } });
});

test('ACK limpa campo da mesma revisão e conserva demais metadados do rascunho', async () => {
  writeDraft('srv1', 'sess', { version: 1, text: 'legenda', revision: 7, transcript: '/first',
    attachments: [{ uri: 'file:///own/image', name: 'image.jpg', mime: 'image/jpeg', kind: 'image' }], submission: null });
  const requests = fetchManual();
  const sending = chatStore('srv1', 'sess').send('legenda — 📎 imagem: /uploaded/image.jpg', 7);
  requests[0].responder(null);
  await sending;
  expect(readDraft('srv1', 'sess')).toMatchObject({ text: '', revision: 8, transcript: '/first', submission: null,
    attachments: [{ uri: 'file:///own/image', name: 'image.jpg' }] });
});

test('history recuperado reconcilia eco preservado sem duplicar user_msg', async () => {
  const chat = chatStore('srv1', 'sess');
  historyResponses = [[]];
  chat.retain(); await tick();
  vi.stubGlobal('fetch', vi.fn(async () => new Response('{}', { status: 200 })));
  await chat.send('oi');
  chat.release();
  vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify([ev({ id: 'real:1', text: 'oi' })]), { status: 200 })));
  chat.retain(); await tick();
  expect(chat.use.getState().pending).toEqual([]);
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['real:1']);
  chat.release();
});

describe('primeiro plano', () => {
  test.each([
    { live: ev({ id: 'live', text: 'Ao vivo' }), tail: [ev({ id: 'rest' })], ids: ['rest', 'live'] },
    { live: ev({ id: 'old', text: 'Versão ao vivo' }), tail: [ev({ id: 'rest' })], ids: ['rest', 'old'] },
    { live: ev({ id: 'live', text: 'Ao vivo' }),
      tail: [ev({ id: 'real', text: 'Mesmo texto' }), ev({ id: 'queued-new', text: 'Mesmo texto' })],
      ids: ['real', 'queued-new', 'live'] },
  ])('retry sem costura conserva os eventos recebidos durante a consulta: $ids', async ({ live, tail, ids }) => {
    const requests = fetchManual();
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    requests[0].responder([ev({ id: 'old', text: 'Conversa anterior' })]);
    await tick();
    const source = created[0];
    chat.retry();
    expect(source.close).not.toHaveBeenCalled();
    source.trigger('message', JSON.stringify(live));
    requests[1].responder(tail);
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(ids);
    expect(chat.use.getState().events.at(-1)?.text).toBe(live.text);
    chat.release();
  });

  test('fundo fecha stream e timers sem perder conversa; volta sincroniza uma vez sem duplicar', async () => {
    // Relógio falso: a espera real do backoff estourava o limite do teste com a máquina carregada.
    vi.useFakeTimers();
    try {
    const tick = () => vi.advanceTimersByTimeAsync(0);
    const pedidos = fetchManual();
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    pedidos[0].responder([ev({ id: 'a:1' }), ev({ id: 'a:2', kind: 'assistant_msg', text: 'olá' })]);
    await tick();
    created[0].trigger('message', JSON.stringify(ev({ id: 'a:3', kind: 'assistant_msg', text: 'três' })), 'a:3');
    const pergunta = { questions: [{ header: 'H', question: 'Q?', multiSelect: false, options: [{ label: 'A' }] }] };
    created[0].trigger('ask_question', JSON.stringify(pergunta));
    created[0].fail(); // backoff agendado: o fundo precisa desarmá-lo

    chat.setForeground(false);
    expect(created[0].close).toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(3_100);
    expect(created).toHaveLength(1);
    expect(pedidos).toHaveLength(1);
    const s = chat.use.getState();
    expect(s.events.map((e) => e.id)).toEqual(['a:1', 'a:2', 'a:3']);
    expect(s.askOpen).toBe(true);

    chat.setForeground(true);
    chat.setForeground(true); // volta repetida não abre segunda leitura
    expect(pedidos).toHaveLength(2);
    expect(pedidos[1].url).toContain('10.0.0.1:8765/api/sessions/sess/history?limit=400');
    pedidos[1].responder([ev({ id: 'a:2', kind: 'assistant_msg', text: 'olá' }),
      ev({ id: 'a:3', kind: 'assistant_msg', text: 'três' }), ev({ id: 'a:4', kind: 'assistant_msg', text: 'quatro' })],
    { etag: '"v1"' });
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['a:1', 'a:2', 'a:3', 'a:4']);
    expect(chat.use.getState().askOpen).toBe(true);
    expect(created).toHaveLength(2);
    expect(created[1].url).toContain('last_event_id=a%3A3');

    // A próxima volta pergunta pelo ETag guardado; 304 não mexe na lista.
    chat.setForeground(false);
    chat.setForeground(true);
    expect(new Headers(pedidos[2].init?.headers).get('If-None-Match')).toBe('"v1"');
    pedidos[2].responder(null, { status: 304 });
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['a:1', 'a:2', 'a:3', 'a:4']);
    expect(created).toHaveLength(3);
    chat.release();
    } finally {
      vi.useRealTimers();
    }
  });

  describe('reenvio que não alcança o histórico da abertura', () => {
    const line = (id: number | string) => ev({ id: typeof id === 'number' ? `s:${id}` : id, kind: 'assistant_msg', text: `linha ${id}` });
    const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => from + i);
    const shown = (chat: ReturnType<typeof chatStore>) => chat.use.getState().events.map((e) => e.id);
    const opened = (...ids: (number | string)[]) => openedWith({}, ...ids);
    async function openedWith(headers: { etag?: string; cursor?: string }, ...ids: (number | string)[]) {
      const requests = fetchManual();
      const chat = chatStore('srv1', 'sess');
      chat.retain();
      requests[0].responder(ids.map(line), headers);
      await vi.advanceTimersByTimeAsync(0);
      const send = (id: number | string, at = `s:${id}`) => created.at(-1)!.trigger('message', JSON.stringify(line(id)), at);
      return { requests, chat, send };
    }
    beforeEach(() => { vi.useFakeTimers(); });
    afterEach(() => { vi.useRealTimers(); });

    test('300 linhas gravadas entre o histórico e a conexão aparecem sem reabrir a conversa', async () => {
      const { requests, chat, send } = await opened(...range(1, 400));
      expect(created[0].url).toContain('settled=1');
      // O servidor reenvia só as 200 últimas linhas: de 401 a 500 não chegam por aqui.
      for (const id of range(501, 700)) send(id);
      created[0].trigger('caught_up', '{}');
      send(701);
      requests[1].responder(range(301, 700).map(line));
      await vi.advanceTimersByTimeAsync(0);
      expect(shown(chat)).toEqual(range(1, 701).map((id) => `s:${id}`));
      chat.release();
    });

    test('reenvio que alcança o histórico não relê nada', async () => {
      const { requests, chat, send } = await opened(1, 2, 3);
      send(2); send(3); send(4);
      created[0].trigger('caught_up', '{}');
      expect(requests).toHaveLength(1);
      expect(shown(chat)).toEqual(['s:1', 's:2', 's:3', 's:4']);
      created[0].fail();
      await vi.advanceTimersByTimeAsync(3_100);
      expect(created[1].url).toContain('last_event_id=s%3A4');
      expect(created[1].url).not.toContain('settled');
      chat.release();
    });

    test('conexão que caiu antes de provar continua devendo a releitura na seguinte', async () => {
      const { requests, chat, send } = await opened(1, 2);
      send(5);
      created[0].fail();
      await vi.advanceTimersByTimeAsync(3_100);
      expect(created[1].url).toContain('last_event_id=s%3A5');
      expect(created[1].url).toContain('settled=1');
      send(5);
      created[1].trigger('caught_up', '{}');
      requests[1].responder([2, 3, 4, 5].map(line));
      await vi.advanceTimersByTimeAsync(0);
      expect(shown(chat)).toEqual(['s:1', 's:2', 's:3', 's:4', 's:5']);
      chat.release();
    });

    test('cauda nova além do que a tela tinha troca a lista, sem nota local nem bolha da fila de sobra', async () => {
      const { requests, chat, send } = await opened(1, 2, 'local-nota', 'queued-q');
      send(9);
      created[0].trigger('caught_up', '{}');
      requests[1].responder([7, 8, 9].map(line));
      await vi.advanceTimersByTimeAsync(0);
      expect(shown(chat)).toEqual(['s:7', 's:8', 's:9']);
      chat.loadOlder();
      expect(new URL(requests[2].url).searchParams.get('before')).toBe('s:7');
      chat.release();
    });

    test('na troca da lista a mensagem real leva a bolha que sumiu, não a de mesmo texto que ainda espera', async () => {
      const queued = (id: string) => ev({ id, text: 'ok' });
      const requests = fetchManual();
      const chat = chatStore('srv1', 'sess');
      chat.retain();
      requests[0].responder([line(1), queued('queued-a'), queued('queued-b')]);
      await vi.advanceTimersByTimeAsync(0);
      created[0].trigger('message', JSON.stringify(line(9)), 's:9');
      created[0].trigger('caught_up', '{}');
      requests[1].responder([line(7), ev({ id: 's:8', text: 'ok' }), line(9), queued('queued-a')]);
      await vi.advanceTimersByTimeAsync(0);
      expect(shown(chat)).toEqual(['s:7', 's:8', 's:9', 'queued-a']);
      chat.release();
    });

    test('o que entra no meio não apaga a ferramenta nem a prévia que estão ao vivo', async () => {
      const { requests, chat, send } = await opened(1, 2);
      send(5);
      created[0].trigger('ferramenta', JSON.stringify({ text: JSON.stringify({ nome: 'Bash', input: {} }) }));
      created[0].trigger('preview', JSON.stringify({ text: 'escrevendo' }));
      await vi.advanceTimersByTimeAsync(1_000);
      created[0].trigger('caught_up', '{}');
      requests[1].responder([line(2), ev({ id: 's:3', kind: 'tool_use', tool_name: 'Read' }), line(4), line(5)]);
      await vi.advanceTimersByTimeAsync(0);
      expect(shown(chat)).toEqual(['s:1', 's:2', 's:3', 's:4', 's:5']);
      expect(chat.use.getState().ferramenta?.nome).toBe('Bash');
      expect(chat.use.getState().preview).toBe('escrevendo');
      chat.release();
    });

    test('na troca da lista a resposta que veio depois do que a tela tinha tira a prévia dela', async () => {
      const { requests, chat, send } = await opened(1, 2);
      send(8);
      created[0].trigger('preview', JSON.stringify({ text: 'linha 9' }));
      await vi.advanceTimersByTimeAsync(1_000);
      expect(chat.use.getState().preview).toBe('linha 9');
      created[0].trigger('caught_up', '{}');
      requests[1].responder([7, 8, 9].map(line));
      await vi.advanceTimersByTimeAsync(1_000);
      expect(shown(chat)).toEqual(['s:7', 's:8', 's:9']);
      expect(chat.use.getState().preview).toBe('');
      chat.release();
    });

    test('id que o transcript repete não prova alcance; quem decide é o evento seguinte', async () => {
      const { requests, chat, send } = await opened('held:a', 1, 2);
      send('held:a', 's:4');
      send(5);
      created[0].trigger('caught_up', '{}');
      expect(requests).toHaveLength(2);
      chat.release();
    });

    test('/clear entre o histórico e a conexão mostra só a conversa nova', async () => {
      const { requests, chat, send } = await opened(1, 2);
      send('nova:1', 'nova:1');
      created[0].trigger('caught_up', '{}');
      requests[1].responder(['nova:1', 'nova:2'].map(line));
      await vi.advanceTimersByTimeAsync(0);
      expect(shown(chat)).toEqual(['nova:1', 'nova:2']);
      chat.release();
    });

    async function returned(chat: ReturnType<typeof chatStore>, requests: Pedido[], ids: (number | string)[] | null,
      opts: { status?: number; etag?: string; cursor?: string }) {
      chat.setForeground(false);
      chat.setForeground(true);
      requests.at(-1)!.responder(ids && ids.map(line), opts);
      await vi.advanceTimersByTimeAsync(0);
    }

    test('abertura com o cursor do histórico conecta nele, recebe o que foi gravado no meio e a volta pergunta pelo ETag', async () => {
      const { requests, chat, send } = await openedWith({ etag: '"v1"', cursor: 's:3' }, 1, 2, 3);
      expect(created[0].url).toContain('last_event_id=s%3A3');
      for (const id of [3, 4, 5]) send(id);
      created[0].trigger('caught_up', '{}');
      expect(requests).toHaveLength(1);
      expect(shown(chat)).toEqual(['s:1', 's:2', 's:3', 's:4', 's:5']);

      await returned(chat, requests, null, { status: 304 });
      expect(new Headers(requests[1].init?.headers).get('If-None-Match')).toBe('"v1"');
      // O 304 não traz cursor: vale o que a conversa já alcançou.
      expect(created[1].url).toContain('last_event_id=s%3A5');
      expect(shown(chat)).toEqual(['s:1', 's:2', 's:3', 's:4', 's:5']);
      chat.release();
    });

    test('reenvio longo de um cursor velho é cortado e a cauda entra de uma vez, sem repetir o cursor', async () => {
      const { requests, chat, send } = await openedWith({ etag: '"v1"', cursor: 's:1' }, 1);
      for (const id of range(1, 300)) send(id);
      expect(requests).toHaveLength(2);
      expect(shown(chat).length).toBeLessThan(50);
      expect(new Headers(requests[1].init?.headers).get('If-None-Match')).toBeNull();
      requests[1].responder(range(101, 500).map(line), { cursor: 's:1' });
      await vi.advanceTimersByTimeAsync(0);
      expect(created).toHaveLength(2);
      expect(created[1].url).not.toContain('last_event_id');
      expect(shown(chat)).toEqual(range(101, 500).map((id) => `s:${id}`));
      chat.release();
    });

    test('conversa que recomeça no meio da conexão não é tomada por reenvio longo', async () => {
      const { requests, chat } = await openedWith({ cursor: 's:5' }, 1, 5);
      created[0].trigger('reset', '{}');
      for (const id of range(1, 100)) created[0].trigger('message', JSON.stringify(line(`n:${id}`)), `n:${id}`);
      expect(requests).toHaveLength(2);
      expect(created).toHaveLength(1);
      chat.release();
    });

    test('muitos eventos ao vivo, depois do retrato, não são tomados por reenvio', async () => {
      const { requests, chat, send } = await openedWith({ cursor: 's:1' }, 1);
      send(1);
      created[0].trigger('state', JSON.stringify({ state: 'working' }));
      for (const id of range(2, 100)) send(id);
      expect(requests).toHaveLength(1);
      expect(shown(chat)).toEqual(range(1, 100).map((id) => `s:${id}`));
      chat.release();
    });

    test('volta do fundo continua do cursor da cauda, não do que a conexão antiga tinha alcançado', async () => {
      const { requests, chat, send } = await openedWith({ cursor: 's:2' }, 1, 2);
      send(2); send(3);
      await returned(chat, requests, [1, 2, 3, 4, 5, 6], { cursor: 's:6' });
      expect(created[1].url).toContain('last_event_id=s%3A6');
      send(6); send(7);
      created[1].trigger('caught_up', '{}');
      expect(requests).toHaveLength(2);
      expect(shown(chat)).toEqual(range(1, 7).map((id) => `s:${id}`));
      chat.release();
    });

    test('volta sem costura troca a lista e continua do cursor dela', async () => {
      const { requests, chat, send } = await openedWith({ cursor: 's:2' }, 1, 2);
      send(2);
      await returned(chat, requests, [7, 8, 9], { cursor: 's:9' });
      expect(created[1].url).toContain('last_event_id=s%3A9');
      expect(shown(chat)).toEqual(['s:7', 's:8', 's:9']);
      chat.release();
    });

    test('servidor sem o cursor: a abertura conecta sem posição e a volta usa a da conexão', async () => {
      const { requests, chat, send } = await opened(1, 2);
      expect(created[0].url).not.toContain('last_event_id');
      send(2); send(3);
      await returned(chat, requests, [1, 2, 3, 4], {});
      expect(created[1].url).toContain('last_event_id=s%3A3');
      expect(created[1].url).not.toContain('settled');
      expect(shown(chat)).toEqual(['s:1', 's:2', 's:3', 's:4']);
      chat.release();
    });

    test('cursor de uma leitura mais velha que a conexão não a faz recuar', async () => {
      const { requests, chat, send } = await openedWith({ cursor: 's:2' }, 1, 2);
      chat.retry();
      send(2); send(3);
      requests[1].responder([1, 2].map(line), { cursor: 's:2' });
      await vi.advanceTimersByTimeAsync(0);
      created[0].fail();
      await vi.advanceTimersByTimeAsync(3_100);
      expect(created[1].url).toContain('last_event_id=s%3A3');
      expect(shown(chat)).toEqual(['s:1', 's:2', 's:3']);
      chat.release();
    });

    test('/clear entre o histórico com cursor e a conexão mostra só a conversa nova', async () => {
      const { requests, chat, send } = await openedWith({ etag: '"v1"', cursor: 's:2' }, 1, 2);
      expect(created[0].url).toContain('settled=1');
      send('nova:1', 'nova:1');
      created[0].trigger('caught_up', '{}');
      requests[1].responder(['nova:1', 'nova:2'].map(line), { cursor: 'nova:2' });
      await vi.advanceTimersByTimeAsync(0);
      expect(shown(chat)).toEqual(['nova:1', 'nova:2']);
      created[0].fail();
      await vi.advanceTimersByTimeAsync(3_100);
      expect(created[1].url).toContain('last_event_id=nova%3A2');
      chat.release();
    });

    test('mensagem retida até a irmã chegar entra depois do cursor do histórico, sem recuá-lo', async () => {
      const { requests, chat, send } = await openedWith({ cursor: 's:5' }, 1, 5, 'local-nota', 'queued-q');
      send(5);
      created[0].trigger('caught_up', '{}');
      expect(requests).toHaveLength(1);
      send('retida', 's:4');
      expect(shown(chat)).toEqual(['s:1', 's:5', 'local-nota', 'queued-q', 'retida']);
      created[0].fail();
      await vi.advanceTimersByTimeAsync(3_100);
      expect(created[1].url).toContain('last_event_id=s%3A5');
      chat.release();
    });

    test('cursor do histórico já provado não deixa a conversa parada devendo prova a cada reconexão', async () => {
      const { requests, chat, send } = await openedWith({ cursor: 's:2' }, 1, 2);
      expect(chat.historyLoaded()).toBe(false);
      send(2);
      expect(chat.historyLoaded()).toBe(true);
      created[0].fail();
      await vi.advanceTimersByTimeAsync(3_100);
      expect(created[1].url).toContain('last_event_id=s%3A2');
      expect(created[1].url).not.toContain('settled');
      expect(chat.historyLoaded()).toBe(true);
      expect(requests).toHaveLength(1);
      chat.release();
    });

    test.each([
      { at: 's:5', id: 'held:a', reads: 1 },
      { at: 's:6', id: 'held:a', reads: 2 },
      { at: 's:5', id: 'queued-q', reads: 2 },
    ])('$id na posição $at com o cursor em s:5 deixa $reads leitura(s) do histórico', async ({ at, id, reads }) => {
      const { requests, chat, send } = await openedWith({ cursor: 's:5' }, 1, 'held:a', 'queued-q');
      send(id, at);
      expect(chat.historyLoaded()).toBe(reads === 1);
      created[0].trigger('caught_up', '{}');
      expect(requests).toHaveLength(reads);
      chat.release();
    });

    test('volta do fundo corrige o texto que o servidor mudou, sem trocar o objeto do que não mudou', async () => {
      const { requests, chat, send } = await openedWith({ cursor: 's:2' }, 1, 2);
      send(2);
      const before = chat.use.getState().events[0];
      chat.setForeground(false);
      chat.setForeground(true);
      requests[1].responder([line(1), { ...line(2), text: 'corrigida' }, line(3)], { cursor: 's:3' });
      await vi.advanceTimersByTimeAsync(0);
      const { events } = chat.use.getState();
      expect(events.map((e) => e.text)).toEqual(['linha 1', 'corrigida', 'linha 3']);
      expect(events[0]).toBe(before);
      expect(created[1].url).toContain('last_event_id=s%3A3');
      chat.release();
    });

    test('releitura que falha é repetida com espera crescente, na mesma conexão', async () => {
      const { requests, chat, send } = await opened(1, 2);
      send(4);
      created[0].trigger('caught_up', '{}');
      for (const wait of [3_000, 6_000, 12_000, 24_000, 30_000, 30_000]) {
        const before = requests.length;
        requests.at(-1)!.responder([], { status: 500 });
        await vi.advanceTimersByTimeAsync(wait - 1);
        expect(requests).toHaveLength(before);
        await vi.advanceTimersByTimeAsync(1);
        expect(requests).toHaveLength(before + 1);
      }
      requests.at(-1)!.responder([1, 2, 3, 4].map(line));
      await vi.advanceTimersByTimeAsync(0);
      expect(shown(chat)).toEqual(['s:1', 's:2', 's:3', 's:4']);
      expect(created).toHaveLength(1);
      chat.release();
    });
  });

  test('consulta antiga não sobrescreve a geração atual', async () => {
    const pedidos = fetchManual();
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    pedidos[0].responder([ev({ id: 'b:1' }), ev({ id: 'b:2' })]);
    await tick();
    chat.loadOlder();
    chat.setForeground(false);
    chat.setForeground(true);
    chat.setForeground(false);
    chat.setForeground(true);
    expect(pedidos).toHaveLength(4);
    pedidos[3].responder([ev({ id: 'b:2' }), ev({ id: 'b:3' })]);
    await tick();
    // Respostas velhas chegando depois (sem costura trocaria a lista inteira).
    pedidos[2].responder([ev({ id: 'velho:9' })]);
    pedidos[1].responder([ev({ id: 'velho:0' }), ev({ id: 'b:1' })]);
    await tick();
    const s = chat.use.getState();
    expect(s.events.map((e) => e.id)).toEqual(['b:1', 'b:2', 'b:3']);
    expect(s.olderFailed).toBe('');
    expect(created).toHaveLength(2);
    chat.release();
  });

  test('cauda sem costura limpa o cursor; reentrada conserva o cursor da conversa preservada', async () => {
    const pedidos = fetchManual();
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    pedidos[0].responder([ev({ id: 'x:1' })]);
    await tick();
    created[0].trigger('message', JSON.stringify(ev({ id: 'x:1' })), 'x:1');
    chat.setForeground(false);
    chat.setForeground(true);
    pedidos[1].responder([ev({ id: 'y:9' })]);
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['y:9']);
    expect(created.at(-1)!.url).not.toContain('last_event_id');

    created.at(-1)!.trigger('message', JSON.stringify(ev({ id: 'y:9' })), 'y:9');
    chat.release();
    chat.retain();
    pedidos[2].responder([ev({ id: 'y:9' })]);
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['y:9']);
    expect(created.at(-1)!.url).toContain('last_event_id=y%3A9');
    chat.release();
  });

  test('store novo respeita o fundo e só conecta com consumidor na volta', async () => {
    historyResponses = [[ev({ id: 'c:1' })]];
    setChatsForeground(false);
    const semConsumidor = chatStore('srv1', 'livre');
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    expect(historyCalls).toBe(0);
    expect(created).toHaveLength(0);

    setChatsForeground(true);
    await tick();
    expect(historyCalls).toBe(1);
    expect(created).toHaveLength(1);
    expect(created[0].url).toContain('/api/sessions/sess/events');
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['c:1']);
    expect(semConsumidor.use.getState().loading).toBe(true);
    chat.release();
  });

  test('primeira carga cortada pelo fundo recarrega inteira na volta', async () => {
    const pedidos = fetchManual();
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    chat.setForeground(false);
    pedidos[0].responder([ev({ id: 'tarde:1' })]);
    await tick();
    expect(chat.use.getState().events).toEqual([]);
    chat.setForeground(true);
    expect(pedidos[1].url).toContain('/history?limit=400');
    expect(new Headers(pedidos[1].init?.headers).get('If-None-Match')).toBeNull();
    pedidos[1].responder([ev({ id: 'd:1' })]);
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['d:1']);
    expect(chat.use.getState().loading).toBe(false);
    chat.release();
  });

  test('envio em voo sobrevive ao fundo e segue ao servidor da conversa', async () => {
    const pedidos = fetchManual();
    const chat = chatStore('srv2', 'sess');
    chat.retain();
    expect(pedidos[0].url).toContain('10.0.0.2:8765/api/sessions/sess/history');
    pedidos[0].responder([]);
    await tick();
    expect(created[0].url).toContain('10.0.0.2:8765/api/sessions/sess/events');

    const envio = chat.send('oi');
    chat.setForeground(false);
    const post = pedidos[1];
    expect(post.url).toContain('10.0.0.2:8765/api/sessions/sess/input');
    expect(post.init?.signal?.aborted ?? false).toBe(false);
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['oi']);
    post.responder([]);
    await envio;
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['oi']);
    chat.release();
  });
});


describe('envio Direto e Jev pelo mesmo rascunho', () => {
  test('Claude com terminal manda direto só o texto novo e mantém o recibo', async () => {
    const chat = chatStore('srv1', 'fila/sess');
    vi.mocked(fetch).mockResolvedValue(new Response(JSON.stringify({ ok: true, delivered: false, steered: true, native: false })));
    await chat.send('usar azul', undefined, { kind: 'direct', terminalClaude: true });
    const [url, init] = vi.mocked(fetch).mock.calls[0];
    expect(url).toBe('http://10.0.0.1:8765/api/sessions/fila%2Fsess/input');
    expect(JSON.parse(init!.body as string)).toEqual({ text: 'usar azul', steer: true });
    expect(readDraft('srv1', 'fila/sess')?.submission).toBeNull();
  });

  test('Jev envia contexto e mostra aviso da decisão sem reenviar', async () => {
    const chat = chatStore('srv1', 'sess');
    vi.mocked(fetch).mockResolvedValue(new Response(JSON.stringify({ ok: true, delivered: false, steered: false, native: false, timing_note: 'work_changed' })));
    await chat.send('usar azul', undefined, { kind: 'jev', task: 'criar tela', message: 'usar azul' });
    expect(JSON.parse(vi.mocked(fetch).mock.calls[0][1]!.body as string)).toEqual({ text: 'usar azul', jev_task: 'criar tela', jev_message: 'usar azul' });
    expect(chat.use.getState().deliveryFeedback).toEqual({ text: m.native_queue_jev_work_changed(), warning: true });
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  test('aviso da entrega some sozinho e não apaga o aviso mais novo', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      const chat = chatStore('srv1', 'sess');
      vi.mocked(fetch).mockResolvedValue(new Response(JSON.stringify({ ok: true, timing_note: 'queue' })));
      await chat.send('usar azul', undefined, { kind: 'jev', task: 'criar tela', message: 'usar azul' });
      expect(chat.use.getState().deliveryFeedback).toEqual({ text: m.native_queue_jev_queued(), warning: false });
      vi.advanceTimersByTime(8_000);
      chat.showDeliveryFeedback({ text: 'mais novo', warning: true });
      vi.advanceTimersByTime(8_000);
      expect(chat.use.getState().deliveryFeedback).toEqual({ text: 'mais novo', warning: true });
      vi.advanceTimersByTime(4_000);
      expect(chat.use.getState().deliveryFeedback).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  test('queda no envio Jev conserva rascunho e eco incertos sem segundo POST', async () => {
    const chat = chatStore('srv1', 'sess');
    vi.mocked(fetch).mockRejectedValue(new TypeError('network'));
    await expect(chat.send('usar azul', undefined, { kind: 'jev', task: 'criar tela', message: 'usar azul' })).rejects.toThrow(m.chat_envio_incerto());
    expect(readDraft('srv1', 'sess')?.submission?.status).toBe('unknown');
    expect(chat.use.getState().pending.map((p) => p.text)).toEqual(['usar azul']);
    expect(chat.use.getState().deliveryFeedback).toBeNull();
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  test('recusa explícita do Jev preserva o campo e remove só o eco recusado', async () => {
    const chat = chatStore('srv1', 'sess');
    vi.mocked(fetch).mockResolvedValue(new Response('{"detail":"runtime_unhealthy"}', { status: 422 }));
    await expect(chat.send('usar azul', undefined, { kind: 'jev', task: 'criar tela', message: 'usar azul' })).rejects.toMatchObject({ status: 422 });
    expect(readDraft('srv1', 'sess')?.submission?.status).toBe('rejected');
    expect(readDraft('srv1', 'sess')?.text).toBe('usar azul');
    expect(chat.use.getState().pending).toEqual([]);
  });
});

describe('envio incerto que a conversa confirma', () => {
  function stubInput(input: () => Promise<Response>) {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (String(url).endsWith('/input')) return input();
      const body = historyResponses[Math.min(historyCalls, historyResponses.length - 1)] ?? [];
      historyCalls++;
      return new Response(JSON.stringify(body), { status: 200 });
    }));
  }
  const agora = () => Date.now() / 1000;

  test('mensagem que aparece na conversa depois da queda apaga o aviso e o texto devolvido', async () => {
    historyResponses = [[]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('como está?')).rejects.toThrow(m.chat_envio_incerto());
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'como está?', submission: { status: 'unknown' } });
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:1', text: 'como está?', ts: agora() })));
    expect(readDraft('srv1', 'sess')).toBeNull();
  });

  test('mensagem que entra na fila do servidor antes da queda não vira aviso de envio incerto', async () => {
    historyResponses = [[]];
    stubInput(async () => {
      created[0].trigger('queue', JSON.stringify({ entries: [{ id: 'q9', text: 'que ci? o pr?', ts: agora() }], removed: [], actions: true }));
      throw new TypeError('Network request failed');
    });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await chat.send('que ci? o pr?');
    expect(readDraft('srv1', 'sess')).toBeNull();
  });

  test('a mesma frase que já esperava na fila antes do envio não confirma o envio novo', async () => {
    historyResponses = [[]];
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    const waiting = JSON.stringify({ entries: [{ id: 'q1', text: 'ok', ts: agora() }], removed: [], actions: true });
    created[0].trigger('queue', waiting);
    stubInput(async () => { throw new TypeError('Network request failed'); });
    await expect(chat.send('ok')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('queue', waiting);
    expect(readDraft('srv1', 'sess')).toMatchObject({ submission: { status: 'unknown' } });
  });

  test('fala do Claude sem horário, que chega na volta do fundo, confirma o envio', async () => {
    historyResponses = [[]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('Chegou sim, tem um monte  de e-mail aqui')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('message', JSON.stringify(ev({ id: 'b9a55066', text: 'Chegou sim, tem um monte  de e-mail aqui', ts: null })));
    expect(readDraft('srv1', 'sess')).toBeNull();
  });

  test('fala sem horário igual que já estava na conversa não confirma', async () => {
    historyResponses = [[ev({ id: 'u:antes', text: 'sim', ts: null })]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('sim')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:antes', text: 'sim', ts: null })));
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'sim', submission: { status: 'unknown' } });
  });

  test('envio antes de o histórico carregar não se confirma por fala antiga sem horário', async () => {
    let releaseHistory!: () => void;
    const gate = new Promise<void>((resolve) => { releaseHistory = resolve; });
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (String(url).endsWith('/input')) throw new TypeError('Network request failed');
      await gate;
      return new Response(JSON.stringify([ev({ id: 'u:antes', text: 'sim', ts: null })]), { status: 200 });
    }));
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('sim')).rejects.toThrow(m.chat_envio_incerto());
    releaseHistory();
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toContain('u:antes');
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'sim', submission: { status: 'unknown' } });
  });

  test('envio com um trecho ainda por reler não se confirma pela fala antiga que a releitura traz', async () => {
    historyResponses = [[ev({ id: 'a:1' })], [ev({ id: 'a:7' }), ev({ id: 'a:8', text: 'sim', ts: null }), ev({ id: 'a:9' })]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    created[0].trigger('message', JSON.stringify(ev({ id: 'a:9' })), 'a:9');
    await expect(chat.send('sim')).rejects.toThrow(m.chat_envio_incerto());
    registrarSucesso('srv1');
    created[0].trigger('caught_up', '{}');
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['a:7', 'a:8', 'a:9']);
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'sim', submission: { status: 'unknown' } });
  });

  test('envio igual ainda a caminho: a fala sem horário pode ser dele e não confirma', async () => {
    historyResponses = [[]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    chat.use.setState({ pending: [{ id: 'pending-anterior', text: 'sim' }] });
    await expect(chat.send('sim')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:anterior', text: 'sim', ts: null })));
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'sim', submission: { status: 'unknown' } });
  });

  test('envio igual a caminho: a mensagem com horário que já estava na conversa segue sem confirmar', async () => {
    historyResponses = [[ev({ id: 'u:ok', text: 'ok', ts: agora() })]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    chat.use.setState({ pending: [{ id: 'pending-anterior', text: 'ok' }] });
    await expect(chat.send('ok')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:ok', text: 'ok', ts: agora() })));
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'ok', submission: { status: 'unknown' } });
  });

  test('conversa trocada depois do envio: fala sem horário da outra não confirma', async () => {
    historyResponses = [[], [ev({ id: 'outra:sim', text: 'sim', ts: null })]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('sim')).rejects.toThrow(m.chat_envio_incerto());
    registrarSucesso('srv1');
    created[0].trigger('reset', '{}');
    await tick();
    expect(chat.use.getState().events.map((e) => e.id)).toContain('outra:sim');
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'sim', submission: { status: 'unknown' } });
  });

  test('reenvio do incerto se confirma pela fala sem horário', async () => {
    historyResponses = [[]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('sim')).rejects.toThrow(m.chat_envio_incerto());
    registrarSucesso('srv1');
    await expect(chat.send('sim')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:sim', text: 'sim', ts: null })));
    expect(readDraft('srv1', 'sess')).toBeNull();
  });

  test('mensagem igual de antes do envio não confirma', async () => {
    historyResponses = [[]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('ok')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:velha', text: 'ok', ts: agora() - 3600 })));
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'ok', submission: { status: 'unknown' } });
  });

  test('queda com o erro nativo do Expo mostra a frase do app, não a mensagem crua', async () => {
    historyResponses = [[]];
    stubInput(async () => { throw new Error('fetch failed: UnexpectedException: A conexão de rede foi perdida.'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('A', undefined, { kind: 'direct', terminalClaude: true })).rejects.toThrow(m.chat_envio_incerto());
    expect(readDraft('srv1', 'sess')).toMatchObject({ submission: { status: 'unknown' } });
  });

  test('"sim" igual que já estava na conversa não confirma o "sim" que caiu', async () => {
    historyResponses = [[ev({ id: 'u:antes', text: 'sim', ts: agora() - 10 })]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('sim')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:antes', text: 'sim', ts: agora() - 10 })));
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'sim', submission: { status: 'unknown' } });
  });

  test('uma linha de outra mensagem não confirma o envio', async () => {
    historyResponses = [[]];
    stubInput(async () => { throw new TypeError('Network request failed'); });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    await expect(chat.send('ok')).rejects.toThrow(m.chat_envio_incerto());
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:2', text: 'ok\ncontinua o plano', ts: agora() })));
    expect(readDraft('srv1', 'sess')).toMatchObject({ text: 'ok', submission: { status: 'unknown' } });
  });

  test('mensagem que chega com o POST em voo: a queda depois não vira erro', async () => {
    historyResponses = [[]];
    let fail: ((error: Error) => void) | undefined;
    stubInput(() => new Promise((_, reject) => { fail = reject; }));
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await tick();
    const sending = chat.send('como está?');
    await vi.waitFor(() => expect(fail).toBeDefined());
    created[0].trigger('message', JSON.stringify(ev({ id: 'u:1', text: 'como está?', ts: agora() })));
    fail!(new TypeError('Network request failed'));
    await expect(sending).resolves.toBeUndefined();
    expect(readDraft('srv1', 'sess')).toBeNull();
  });
});

test('trocar de harness mantém a conversa visível até o novo histórico chegar com o aviso', async () => {
  historyResponses = [
    [ev({ id: 'claude:1', text: 'oi' })],
    [ev({ id: 'transfer:claude:1', text: 'oi' }), ev({ id: 'handoff:1', kind: 'handoff', text: '' })],
  ];
  const chat = chatStore('srv1', 'sess');
  chat.setIdentity({ provider: 'claude', jsonl: '/p/a.jsonl', lifecycle_id: 'k:1' });
  chat.retain();
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['claude:1']);

  chat.setIdentity({ provider: 'codex', jsonl: '/p/rollout.jsonl', lifecycle_id: 'k:1' });
  // Antes do novo histórico voltar, a tela não esvazia nem mostra carregando.
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['claude:1']);
  expect(chat.use.getState().loading).toBe(false);

  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['transfer:claude:1', 'handoff:1']);
  chat.release();
});

test('troca de harness com jsonl nulo não reseta a conversa quando o novo transcript nasce depois', async () => {
  historyResponses = [
    [ev({ id: 'claude:1', text: 'oi' })],
    [ev({ id: 'transfer:claude:1', text: 'oi' }), ev({ id: 'handoff:1', kind: 'handoff', text: '' })],
    [ev({ id: 'transfer:claude:1', text: 'oi' }), ev({ id: 'handoff:1', kind: 'handoff', text: '' }), ev({ id: 'kimi:2', text: 'ok' })],
  ];
  const chat = chatStore('srv1', 'sess');
  chat.setIdentity({ provider: 'claude', jsonl: '/p/a.jsonl', lifecycle_id: 'k:1' });
  chat.retain();
  await tick();

  chat.setIdentity({ provider: 'kimi', jsonl: null, lifecycle_id: 'k:2' });
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['transfer:claude:1', 'handoff:1']);

  chat.setIdentity({ provider: 'kimi', jsonl: '/p/kimi.jsonl', lifecycle_id: 'k:2' });
  // Não pode limpar a lista (resetConversation) quando o primeiro transcript do novo harness aparece.
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['transfer:claude:1', 'handoff:1']);
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['transfer:claude:1', 'handoff:1', 'kimi:2']);
  chat.release();
});

test('rebind após 4xx no SSE limpa sseRecusado e não abre SSE enquanto o novo histórico falhar', async () => {
  let call = 0;
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => {
      call++;
      if (call === 1) return new Response(JSON.stringify([ev({ id: 'claude:1', text: 'oi' })]), { status: 200 });
      if (call === 2) return new Response(JSON.stringify({ detail: 'indisponível' }), { status: 503 });
      return new Response(
        JSON.stringify([ev({ id: 'transfer:claude:1', text: 'oi' }), ev({ id: 'handoff:1', kind: 'handoff', text: '' })]),
        { status: 200 },
      );
    }),
  );
  const chat = chatStore('srv1', 'sess');
  chat.setIdentity({ provider: 'claude', jsonl: '/p/a.jsonl', lifecycle_id: 'k:1' });
  chat.retain();
  await tick();
  const sseBefore = created.length;

  chat.use.setState({ sseRecusado: true });
  chat.setIdentity({ provider: 'codex', jsonl: '/p/rollout.jsonl', lifecycle_id: 'k:2' });
  expect(chat.use.getState().sseRecusado).toBe(false);
  await tick();
  // Como o /history falhou com replaceOnHistory ativo, não pode abrir SSE sobre os eventos antigos.
  expect(created.length).toBe(sseBefore);
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['claude:1']);

  chat.retry();
  await tick();
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['transfer:claude:1', 'handoff:1']);
  expect(created.length).toBe(sseBefore + 1);
  chat.release();
});

test('rebind com /history falhando lê de novo sozinho e só então abre o SSE', async () => {
  vi.useFakeTimers();
  try {
    let call = 0;
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => {
        call++;
        if (call === 1) return new Response(JSON.stringify([ev({ id: 'claude:1', text: 'oi' })]), { status: 200 });
        if (call === 2) return new Response(JSON.stringify({ detail: 'indisponível' }), { status: 503 });
        return new Response(
          JSON.stringify([ev({ id: 'transfer:claude:1', text: 'oi' }), ev({ id: 'handoff:1', kind: 'handoff', text: '' })]),
          { status: 200 },
        );
      }),
    );
    const chat = chatStore('srv1', 'sess');
    chat.setIdentity({ provider: 'claude', jsonl: '/p/a.jsonl', lifecycle_id: 'k:1' });
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    const sseBefore = created.length;

    chat.setIdentity({ provider: 'codex', jsonl: '/p/rollout.jsonl', lifecycle_id: 'k:1' });
    await vi.advanceTimersByTimeAsync(0);
    expect(created.length).toBe(sseBefore);

    await vi.advanceTimersByTimeAsync(3_000);
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['transfer:claude:1', 'handoff:1']);
    expect(chat.use.getState().error).toBe('');
    expect(created.length).toBe(sseBefore + 1);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test('applySteer atrasado de antes do rebind não ressuscita bolha antiga', async () => {
  historyResponses = [
    [ev({ id: 'claude:1', text: 'oi' }), ev({ id: 'queued-a', text: 'fila', queued_delivered: false })],
    [
      ev({ id: 'transfer:claude:1', text: 'oi' }),
      ev({ id: 'handoff:1', kind: 'handoff', text: '' }),
      ev({ id: 'queued-nova', text: 'nova', queued_delivered: false }),
    ],
  ];
  const chat = chatStore('srv1', 'sess');
  chat.setIdentity({ provider: 'kimi', jsonl: '/p/k.jsonl', lifecycle_id: 'k:1' });
  chat.retain();
  await tick();
  const genBefore = chat.generation();

  chat.setIdentity({ provider: 'codex', jsonl: '/p/rollout.jsonl', lifecycle_id: 'k:2' });
  // Resposta atrasada do steer chega enquanto o novo histórico está em voo (e também depois dele): ignorada.
  chat.applySteer({ queued_ids: ['queued-a'] }, genBefore);
  await tick();
  const revAfter = chat.use.getState().eventsRevision;
  chat.applySteer({ promoted: true, queued_ids: ['queued-a'] }, genBefore);
  expect(chat.use.getState().events.map((e) => e.id)).toEqual(['transfer:claude:1', 'handoff:1', 'queued-nova']);
  expect(chat.use.getState().eventsRevision).toBe(revAfter);
  chat.release();
});

test('descarta conversas inativas acima do teto LRU (10 fg / 6 bg / 1 no warning) preservando retidas e com estado pendente', async () => {
  vi.useFakeTimers();
  try {
    const stores: ReturnType<typeof chatStore>[] = [];
    for (let i = 1; i <= 14; i++) {
      const s = chatStore('srv1', `s${i}`);
      s.retain();
      await vi.advanceTimersByTimeAsync(0);
      stores.push(s);
    }

    // s1 fica retida; s2 tem mensagem pendente; s3 tem mutação de fila em curso; s4..s14 (11) ficam inativas comuns.
    stores[1].use.setState({ pending: [{ id: 'p1', text: 'enviando', solid: true }] });
    stores[2].use.setState({ queueBusy: true });
    for (let i = 1; i < stores.length; i++) stores[i].release();

    // Teto 10 em primeiro plano: s4 (a mais antiga das 11 inativas) foi descartada; s5..s14 seguem quentes.
    expect(chatStore('srv1', 's1')).toBe(stores[0]);
    expect(chatStore('srv1', 's2')).toBe(stores[1]);
    expect(chatStore('srv1', 's3')).toBe(stores[2]);
    for (let i = 4; i < stores.length; i++) expect(chatStore('srv1', `s${i + 1}`)).toBe(stores[i]);
    // s4 foi descartada e recriar aqui a coloca no fim da fila LRU (s5..s14 + s4_nova = 11 elegíveis; s5 sai pelo teto 10).
    const recreatedS4 = chatStore('srv1', 's4');
    expect(recreatedS4).not.toBe(stores[3]);

    // Em segundo plano mantém exatamente 6 inativas quentes (s10..s14 + s4_nova), descartando s6..s9.
    setChatsForeground(false);
    expect(chatStore('srv1', 's1')).toBe(stores[0]);
    expect(chatStore('srv1', 's2')).toBe(stores[1]);
    expect(chatStore('srv1', 's3')).toBe(stores[2]);
    for (let i = 9; i < stores.length; i++) expect(chatStore('srv1', `s${i + 1}`)).toBe(stores[i]);
    expect(chatStore('srv1', 's4')).toBe(recreatedS4);
    const recreatedS9 = chatStore('srv1', 's9');
    expect(recreatedS9).not.toBe(stores[8]);

    // Aviso real de memória do sistema reduz para exatamente 1 inativa elegível (recreatedS9, a mais recente), mantendo retidas e protegidas.
    await trimMemoryOnWarning();
    expect(chatStore('srv1', 's1')).toBe(stores[0]);
    expect(chatStore('srv1', 's2')).toBe(stores[1]);
    expect(chatStore('srv1', 's3')).toBe(stores[2]);
    expect(chatStore('srv1', 's9')).toBe(recreatedS9);
    expect(chatStore('srv1', 's14')).not.toBe(stores[13]);

    stores[0].release();
    setChatsForeground(true);
  } finally {
    vi.useRealTimers();
  }
});

test('ao sair da conversa, poda o histórico inativo acima de 400 eventos mantendo a cauda recente', async () => {
  vi.useFakeTimers();
  try {
    const many = Array.from({ length: 460 }, (_, i) => ev({ id: `e:${i}`, text: `msg-${i}` }));
    historyResponses = [many];
    const chat = chatStore('srv1', 'longa');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events).toHaveLength(460);
    chat.use.setState({ olderDone: true });

    chat.release();
    expect(chat.use.getState().events).toHaveLength(400);
    expect(chat.use.getState().events[0].id).toBe('e:60');
    expect(chat.use.getState().events[399].id).toBe('e:459');
    expect(chat.use.getState().olderDone).toBe(false);
  } finally {
    vi.useRealTimers();
  }
});

test('reabrir a conversa só acrescenta o que chegou com ela fechada, sem refazer a lista', async () => {
  vi.useFakeTimers();
  try {
    const all = Array.from({ length: 402 }, (_, i) => ev({ id: `e:${i}`, text: `msg-${i}` }));
    historyResponses = [all.slice(0, 400), all.slice(2)];
    const chat = chatStore('srv1', 'reaberta');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    chat.use.setState({ olderFailed: 'failed' });
    chat.release();
    const before = chat.use.getState();
    expect(before.olderFailed).toBe('');

    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    const after = chat.use.getState();
    expect(after.events.map((e) => e.id)).toEqual(all.map((e) => e.id));
    expect(after.eventsRevision).toBe(before.eventsRevision);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

test.each([
  ['uma antiga', ['e:0', 'e:1'], 'continua'],
  ['uma que também chegou agora', ['e:1'], 'continua'],
  ['uma antiga que começa igual', ['e:0', 'e:1'], 'pode executar'],
])('reabrir mostra a mensagem da fila que repete o texto de %s', async (_case, had, text) => {
  vi.useFakeTimers();
  try {
    const all = [ev({ id: 'e:1', kind: 'assistant_msg', text: 'pronto' }), ev({ id: 'e:0', text: text === 'continua' ? text : `${text} o plano agora` }),
      ev({ id: 'queued-9', text, ts: 1_700_000_100 })];
    historyResponses = [all.filter((e) => had.includes(e.id)), all];
    const chat = chatStore('srv1', 'repetida');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    chat.release();

    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    expect(chat.use.getState().events.map((e) => e.id)).toEqual(['e:1', 'e:0', 'queued-9']);
    chat.release();
  } finally {
    vi.useRealTimers();
  }
});

describe('o que chega ao vivo é desenhado em lote', () => {
  const line = (id: number, extra: Partial<ChatEvent> = {}) => ev({ id: `s:${id}`, kind: 'assistant_msg', text: `linha ${id}`, ...extra });
  const upTo = (last: number) => Array.from({ length: last }, (_, i) => `s:${i + 1}`);
  const ids = (chat: ReturnType<typeof chatStore>) => chat.use.getState().events.map((e) => e.id);

  beforeEach(() => { vi.useFakeTimers(); _resetChatsForTests(0, 0, true); });
  afterEach(() => { vi.useRealTimers(); });

  // Conversa com `s:1` do histórico; `draws` guarda o que a tela recebeu a cada aviso do store.
  async function opened(...later: ChatEvent[][]) {
    historyResponses = [[line(1)], ...later];
    const chat = chatStore('srv1', 'lote');
    chat.retain();
    await vi.advanceTimersByTimeAsync(0);
    const draws: { ids: string[]; preview: string }[] = [];
    chat.use.subscribe((s) => { draws.push({ ids: s.events.map((e) => e.id), preview: s.preview }); });
    const trigger = (type: string, data: unknown = {}, id?: string) => created.at(-1)!.trigger(type, JSON.stringify(data), id);
    const send = (id: number, extra?: Partial<ChatEvent>) => trigger('message', line(id, extra), `s:${id}`);
    return { chat, draws, trigger, send };
  }

  // A mesma, já em dia com o servidor e com o ritmo em silêncio.
  async function live(...later: ChatEvent[][]) {
    const open = await opened(...later);
    open.send(1);
    open.trigger('state', { session: 'lote', state: 'working' });
    await vi.advanceTimersByTimeAsync(100);
    open.draws.length = 0;
    return open;
  }

  test('rajada vira dois desenhos, na ordem, com o primeiro evento na hora', async () => {
    const { chat, draws, send } = await live();
    const first = chat.use.getState().events[0];
    for (let id = 2; id <= 31; id++) send(id);
    expect(draws.map((d) => d.ids)).toEqual([upTo(2)]);
    await vi.advanceTimersByTimeAsync(50);
    expect(draws.map((d) => d.ids)).toEqual([upTo(2), upTo(31)]);
    expect(chat.use.getState().events[0]).toBe(first);
    await vi.advanceTimersByTimeAsync(100);
    send(32);
    expect(draws).toHaveLength(3);
    expect(ids(chat)).toEqual(upTo(32));
    chat.release();
  });

  test.each([
    ['caught_up', {}],
    ['state', { session: 'lote', state: 'working' }],
    ['queue', { entries: [], actions: true }],
    ['stats', {}],
  ])('reenvio do começo da conexão sai num desenho só, quando chega %s', async (type, data) => {
    const { chat, draws, trigger, send } = await opened();
    for (let id = 1; id <= 30; id++) send(id);
    expect(draws).toEqual([]);
    trigger(type, data);
    expect(draws.map((d) => d.ids)).toEqual([upTo(30)]);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(draws).toHaveLength(1);
    chat.release();
  });

  test('reenvio sem o aviso do fim aparece no prazo, e daí segue o ritmo do ao vivo', async () => {
    const { chat, draws, send } = await opened();
    send(1); send(2); send(3);
    await vi.advanceTimersByTimeAsync(299);
    expect(draws).toEqual([]);
    await vi.advanceTimersByTimeAsync(1);
    expect(draws.map((d) => d.ids)).toEqual([upTo(3)]);
    send(4);
    await vi.advanceTimersByTimeAsync(50);
    expect(draws.map((d) => d.ids)).toEqual([upTo(3), upTo(4)]);
    chat.release();
  });

  test('reenvio longo de cursor velho continua cortado no meio do lote', async () => {
    const requests = fetchManual();
    const chat = chatStore('srv1', 'lote');
    chat.retain();
    requests[0].responder([line(1)], { cursor: 's:1' });
    await vi.advanceTimersByTimeAsync(0);
    const draws = vi.fn();
    chat.use.subscribe(draws);
    for (let id = 1; id <= 300; id++) created[0].trigger('message', JSON.stringify(line(id)), `s:${id}`);
    expect(requests).toHaveLength(2);
    expect(draws).toHaveBeenCalledTimes(1);
    expect(ids(chat).length).toBeLessThan(50);
    chat.release();
  });

  test('a bolha da fila e a mensagem real no mesmo lote deixam só a real, no lugar dela', async () => {
    const { chat, draws, trigger, send } = await live();
    send(2);
    trigger('message', ev({ id: 'queued-a', text: 'faz isso' }));
    send(3, { kind: 'user_msg', text: 'faz isso' });
    send(4);
    await vi.advanceTimersByTimeAsync(50);
    expect(draws.map((d) => d.ids)).toEqual([upTo(2), upTo(4)]);
    chat.release();
  });

  test.each(['na hora', 'no quadro seguinte'])('a prévia some no mesmo desenho em que a resposta entra: %s', async (when) => {
    const { chat, draws, trigger, send } = await live();
    trigger('preview', { text: 'escrevendo', md: true });
    await vi.advanceTimersByTimeAsync(100);
    if (when === 'no quadro seguinte') send(2, { kind: 'tool_use', tool_name: 'Bash' });
    send(3);
    await vi.advanceTimersByTimeAsync(100);
    expect(draws.at(-1)).toMatchObject({ preview: '' });
    expect(ids(chat)).toContain('s:3');
    for (const draw of draws) expect(draw.preview === 'escrevendo').toBe(!draw.ids.includes('s:3'));
    chat.release();
  });

  test('quem lê o store para decidir recebe o que ainda espera o quadro', async () => {
    const { chat, draws, send } = await live();
    send(2); send(3);
    expect(draws.map((d) => d.ids)).toEqual([upTo(2)]);
    expect(ids(chat)).toEqual(upTo(3));
    chat.release();
  });

  test('pergunta não espera o quadro e leva junto o que veio antes dela', async () => {
    const { chat, draws, trigger, send } = await live();
    send(2); send(3);
    expect(draws.at(-1)!.ids).toEqual(upTo(2));
    trigger('ask_question', { questions: [{ header: 'H', question: 'Q?', multiSelect: false, options: [{ label: 'A', description: 'd' }] }] });
    expect(chat.use.getState().askOpen).toBe(true);
    expect(draws.at(-1)!.ids).toEqual(upTo(3));
    chat.release();
  });

  test('a mensagem que confirma um envio incerto avisa o campo sem esperar o quadro', async () => {
    vi.setSystemTime(1_800_000_000_000);
    const { chat, send } = await live();
    const history = globalThis.fetch;
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: RequestInit) => {
      if (String(url).endsWith('/input')) throw new TypeError('Network request failed');
      return history(url, init);
    }));
    await expect(chat.send('como está?')).rejects.toThrow(m.chat_envio_incerto());
    send(2);
    const before = chat.use.getState().draftUpdate;
    const told: number[] = [];
    chat.use.subscribe((s) => { told.push(s.draftUpdate); });
    send(3, { kind: 'user_msg', text: 'como está?', ts: 1_800_000_001 });
    expect(readDraft('srv1', 'lote')).toBeNull();
    expect(told.at(-1)).toBeGreaterThan(before);
    chat.release();
  });

  test('reset no meio do lote esvazia na hora, e o que esperava não volta', async () => {
    const { chat, draws, trigger, send } = await live([line(9)]);
    send(2); send(3);
    trigger('reset');
    expect(chat.use.getState()).toMatchObject({ events: [], loading: true });
    await vi.advanceTimersByTimeAsync(500);
    expect(ids(chat)).toEqual(['s:9']);
    expect(draws.some((d) => d.ids.includes('s:3'))).toBe(false);
    chat.release();
  });

  test('ida ao fundo no meio do lote mostra o que esperava, e a volta continua dele', async () => {
    const { chat, draws, send } = await live([1, 2, 3].map((id) => line(id)));
    send(2); send(3);
    chat.setForeground(false);
    expect(draws.at(-1)!.ids).toEqual(upTo(3));
    chat.setForeground(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(created).toHaveLength(2);
    expect(created[1].url).toContain('last_event_id=s%3A3');
    expect(ids(chat)).toEqual(upTo(3));
    chat.release();
  });

  test('soltar a tela no meio do lote guarda o que esperava e não deixa desenho para depois', async () => {
    const { chat, draws, send } = await live();
    send(2); send(3);
    chat.release();
    expect(draws.at(-1)!.ids).toEqual(upTo(3));
    const count = draws.length;
    await vi.advanceTimersByTimeAsync(500);
    expect(draws).toHaveLength(count);
  });

  test('conexão que cai no meio do reenvio: o cursor da próxima é o do que já está na tela', async () => {
    const { chat, draws, send } = await opened();
    send(1); send(2); send(3);
    expect(draws).toEqual([]);
    created[0].fail();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(created[1].url).toContain('last_event_id=s%3A3');
    expect(draws.at(-1)!.ids).toEqual(upTo(3));
    chat.release();
  });

  test('envio no meio do lote conta como já vista a mensagem igual que esperava o quadro', async () => {
    const { chat, send } = await live();
    send(2);
    send(3, { kind: 'user_msg', text: 'sim' });
    const sending = chat.send('sim');
    expect(readDraft('srv1', 'lote')?.submission?.seenIds).toEqual(['s:3']);
    expect(ids(chat)).toEqual(upTo(3));
    await sending;
    chat.release();
  });
});
