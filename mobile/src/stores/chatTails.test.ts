import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';
import { configureApi, configureDiag, registrarSucesso, type ChatEvent, type Server } from '@hangar/core';

// Disco em memória: texto e data de cada caminho.
const disk = vi.hoisted(() => ({ files: new Map<string, { text: string; mtime: number | null }>(), fail: false, now: 0, gate: null as Promise<void> | null }));
vi.mock('expo-file-system', () => {
  const path = (parts: unknown[]) => parts.map((p) => (typeof p === 'string' ? p : (p as { uri: string }).uri)).join('/');
  class Entry {
    uri: string;
    constructor(...parts: unknown[]) { this.uri = path(parts); }
    get name() { return this.uri.split('/').pop()!; }
  }
  class Directory extends Entry {
    private get inside() { return [...disk.files.keys()].filter((k) => k.startsWith(`${this.uri}/`)); }
    get exists() { return this.inside.length > 0; }
    get size() { return this.inside.reduce((n, k) => n + disk.files.get(k)!.text.length, 0); }
    create() {}
    delete() { for (const k of this.inside) disk.files.delete(k); }
    list() {
      const names = new Map(this.inside.map((k) => k.slice(this.uri.length + 1).split('/')).map(([first, ...rest]) => [first, rest.length > 0] as const));
      return [...names].map(([name, dir]) => (dir ? new Directory(this, name) : new File(this, name)));
    }
  }
  class File extends Entry {
    get exists() { return disk.files.has(this.uri); }
    get size() { return disk.files.get(this.uri)?.text.length ?? 0; }
    get modificationTime() { return disk.files.get(this.uri)?.mtime ?? null; }
    write(text: string) {
      if (disk.fail) throw new Error('ENOSPC');
      disk.files.set(this.uri, { text, mtime: disk.now });
    }
    async text() { await disk.gate; return disk.files.get(this.uri)!.text; }
    delete() { disk.files.delete(this.uri); }
    moveSync(dest: File) { disk.files.set(dest.uri, disk.files.get(this.uri)!); disk.files.delete(this.uri); }
  }
  return { Directory, File, Paths: { cache: 'cache' } };
});
const machines = vi.hoisted(() => ({ list: [] as Server[] }));
vi.mock('./servers', () => ({ useServers: { getState: () => ({ servers: machines.list }) } }));
vi.mock('../ui/Toast', () => ({ toast: { mod: vi.fn() } }));

import { chatStore, configureChatTails, preopenChat, resetCreatedChat, setChatsForeground, syncChatTranscripts, _resetChatsForTests } from './chat';
import * as chatTails from './chatTails';
import { MAX_TAIL_AGE_MS, MAX_TAIL_CHARS, MAX_TAILS, TAIL_END, keepTailsOf, readTail, saveTail, type SavedTail } from './chatTails';

const NOW = 1_800_000_000_000;
const PATH = 'cache/chat-tails/srv1/sess.jsonl';
const machine = (id: string, extra: Partial<Server> = {}): Server => ({ id, label: id, baseUrl: `http://${id}.test`, token: 't', ...extra });
const say = (id: string, extra: Partial<ChatEvent> = {}) => ({ id, kind: 'assistant_msg', text: `fala ${id}`, ts: 1_700_000_000, ...extra }) as ChatEvent;
const tailOf = (events: ChatEvent[], extra: Partial<SavedTail> = {}): SavedTail =>
  ({ jsonl: '/s.jsonl', provider: 'claude', lifecycle_id: 'v1', key: 's', etag: '"e1"', cursor: 's:2', events, ...extra });
const header = (path = PATH) => JSON.parse(disk.files.get(path)!.text.split('\n')[0]) as SavedTail & { v: number; count: number };
const saved = async (serverId: string, name: string) => (await (await readTail(serverId, name))?.all) ?? null;
const many = (n: number) => Array.from({ length: n }, (_, i) => say(`e${i}`));
const ids = (events: readonly ChatEvent[]) => events.map((e) => e.id);
const advance = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

const setClock = (now: number) => { vi.setSystemTime(now); disk.now = now; };

beforeEach(() => {
  vi.useFakeTimers();
  setClock(NOW);
  disk.files.clear();
  disk.fail = false;
  disk.gate = null;
  machines.list = [machine('srv1'), machine('srv2')];
  for (const s of machines.list) registrarSucesso(s.id);
  // Fora e de volta: o que o teste anterior deixou permitido não vale para este.
  keepTailsOf({ servers: [], vaultReadable: true });
  keepTailsOf({ servers: machines.list, vaultReadable: true });
});

afterEach(() => {
  configureDiag({ registrar: () => {}, novoReq: () => '' });
  _resetChatsForTests();
  configureChatTails(null);
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe('arquivo da conversa', () => {
  test('grava e lê de volta os eventos, com nome de sessão de qualquer letra', async () => {
    expect(await saveTail('srv1', 'revisão/../x', tailOf([say('a'), say('b', { text: 'duas\nlinhas' })]), true)).toBe(true);
    expect([...disk.files.keys()]).toHaveLength(1);
    const { events, ...tail } = tailOf([say('a'), say('b', { text: 'duas\nlinhas' })]);
    expect(await readTail('srv1', 'revisão/../x')).toMatchObject(tail);
    expect(await saved('srv1', 'revisão/../x')).toEqual(events);
    expect(await readTail('srv1', 'outra')).toBeNull();
  });

  test('corte por tamanho guarda o fim e perde a validação do servidor', async () => {
    const big = 'x'.repeat(MAX_TAIL_CHARS / 2);
    await saveTail('srv1', 'sess', tailOf([say('a', { text: big }), say('b', { text: big }), say('c')]), true);
    expect(header()).toMatchObject({ etag: null, cursor: null, count: 2 });
    expect(ids((await saved('srv1', 'sess'))!)).toEqual(['b', 'c']);
  });

  test.each([
    ['versão anterior', (text: string) => text.replace('"v":1', '"v":0')],
    ['linha faltando', (text: string) => text.split('\n').slice(0, -1).join('\n')],
    ['JSON quebrado', (text: string) => text.slice(0, -3)],
  ])('%s é descartada e apagada', async (_name, damage) => {
    await saveTail('srv1', 'sess', tailOf([say('a'), say('b')]), true);
    const file = disk.files.get(PATH)!;
    disk.files.set(PATH, { ...file, text: damage(file.text) });
    expect(await readTail('srv1', 'sess')).toBeNull();
    expect(disk.files.size).toBe(0);
  });

  test('conversa longa entrega o fim na hora e o resto depois', async () => {
    const events = many(TAIL_END + 5);
    await saveTail('srv1', 'sess', tailOf(events), true);
    const tail = (await readTail('srv1', 'sess'))!;
    expect(tail.end).toEqual(events.slice(-TAIL_END));
    await advance(10);
    expect(await tail.all).toEqual(events);
  });

  test('arquivo sem data conta como de agora', async () => {
    await saveTail('srv1', 'sess', tailOf([say('a')]), true);
    disk.files.get(PATH)!.mtime = null;
    keepTailsOf({ servers: [machine('srv1')], vaultReadable: true });
    expect(await readTail('srv1', 'sess')).not.toBeNull();
  });

  test('ficam as mais novas, e a que passou do prazo sai', async () => {
    for (let i = 0; i <= MAX_TAILS; i++) {
      setClock(NOW + i);
      await saveTail('srv1', `s${i}`, tailOf([say('a')]), true);
    }
    expect(disk.files.size).toBe(MAX_TAILS);
    expect(await readTail('srv1', 's0')).toBeNull();
    expect(await readTail('srv1', 's1')).not.toBeNull();
    setClock(NOW + MAX_TAIL_AGE_MS + MAX_TAILS + 1);
    expect(await readTail('srv1', 's1')).toBeNull();
  });

  test('disco que recusa a gravação vai ao diário sem o texto da conversa', async () => {
    const lines: object[] = [];
    configureDiag({ registrar: (event) => { lines.push(event); }, novoReq: () => '' });
    disk.fail = true;
    expect(await saveTail('srv1', 'sess', tailOf([say('a')]), true)).toBe(false);
    expect(lines).toEqual([expect.objectContaining({ evento: 'chat.tail_failed', detalhe: 'save: Error' })]);
    expect(disk.files.size).toBe(0);
  });

  test('máquina removida leva as conversas dela, inclusive a que estava sendo gravada', async () => {
    await saveTail('srv1', 'sess', tailOf([say('a')]), true);
    await saveTail('srv2', 'sess', tailOf([say('a')]), true);
    const pending = saveTail('srv1', 'outra', tailOf([say('b')]), false);
    keepTailsOf({ servers: [machine('srv2')], vaultReadable: true });
    await advance(1_000);
    expect(await pending).toBe(false);
    expect([...disk.files.keys()]).toEqual(['cache/chat-tails/srv2/sess.jsonl']);
  });

  test.each([['desligada', { disabled: true }], ['de convite', { invite: true }], ['com outro endereço', { baseUrl: 'http://outra.test' }]])(
    'máquina %s não fica com conversa guardada', async (_name, extra) => {
      await saveTail('srv1', 'sess', tailOf([say('a')]), true);
      keepTailsOf({ servers: [machine('srv1', extra)], vaultReadable: true });
      expect(disk.files.size).toBe(0);
    });

  test('cofre ilegível não apaga nada', async () => {
    await saveTail('srv1', 'sess', tailOf([say('a')]), true);
    keepTailsOf({ servers: [], vaultReadable: false });
    expect(disk.files.size).toBe(1);
  });
});

type Asked = { limit: string | null; etag: string | null; reply: (events: ChatEvent[] | null, opts?: { status?: number; etag?: string; cursor?: string }) => void };
let asked: Asked[] = [];
type Stream = { url: string; closed: boolean; send: (type: string, data: unknown, id?: string) => void };
let streams: Stream[] = [];

describe('abertura com a conversa guardada', () => {
  const row = { serverId: 'srv1', name: 'sess', jsonl: '/s.jsonl', provider: 'claude', lifecycle_id: 'v1' };

  beforeEach(() => {
    asked = [];
    streams = [];
    configureChatTails(chatTails);
    vi.stubGlobal('fetch', vi.fn((url: string, init?: RequestInit) => new Promise<Response>((resolve) => {
      asked.push({
        limit: new URL(url).searchParams.get('limit'), etag: new Headers(init?.headers).get('If-None-Match'),
        reply: (events, { status = 200, etag, cursor } = {}) => {
          const headers = new Headers();
          if (etag) headers.set('ETag', etag);
          if (cursor) headers.set('x-hangar-history-cursor', cursor);
          resolve(new Response(events && JSON.stringify(events), { status, headers }));
        },
      });
    })));
    configureApi({ getBaseUrl: () => 'http://srv1.test', getToken: () => 't', onUnauthorized: () => {}, origin: null,
      createEventSource: ((url: string) => {
        const listeners: Record<string, ((e: { data: string; lastEventId?: string }) => void)[]> = {};
        const stream: Stream = { url, closed: false, send: (type, data, id) => listeners[type]?.forEach((fn) => fn({ data: JSON.stringify(data), lastEventId: id })) };
        streams.push(stream);
        return { addEventListener: (type: string, fn: never) => { (listeners[type] ??= []).push(fn); }, close: () => { stream.closed = true; }, readyState: 1, onerror: null, onopen: null };
      }) as never });
  });

  async function store(events: ChatEvent[], extra: Partial<SavedTail> = {}) {
    expect(await saveTail('srv1', 'sess', tailOf(events, extra), true)).toBe(true);
  }

  test('desenha o que está no aparelho e, com o 304, segue com os eventos e o cursor de lá', async () => {
    await store([say('a'), say('b', { kind: 'tool_use', lite: { result_lines: 9 } })]);
    const before = disk.files.get(PATH);
    syncChatTranscripts([row]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    expect(ids(chat.use.getState().opening)).toEqual(['a', 'b']);
    expect(chat.use.getState()).toMatchObject({ events: [], loading: true });
    expect(asked[0]).toMatchObject({ limit: '400', etag: '"e1"' });
    asked[0].reply(null, { status: 304 });
    await advance();
    expect(chat.use.getState()).toMatchObject({ opening: [], loading: false });
    expect(ids(chat.use.getState().events)).toEqual(['a', 'b']);
    // O corte continua marcado: é ele que faz a linha buscar o texto inteiro ao abrir.
    expect(chat.use.getState().events[1].lite).toEqual({ result_lines: 9 });
    expect(streams[0].url).toContain('last_event_id=s%3A2');
    chat.release();
    await advance(5_000);
    expect(disk.files.get(PATH)).toBe(before);
  });

  test('a resposta nova do servidor substitui tudo, e o cursor guardado não é usado', async () => {
    await store([say('a'), say('b')]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked[0].reply([say('x')], { etag: '"e2"' });
    await advance();
    expect(ids(chat.use.getState().events)).toEqual(['x']);
    expect(streams[0].url).not.toContain('last_event_id');
    // Nada em comum: a cópia velha também sai do aparelho.
    expect(disk.files.size).toBe(0);
  });

  test('conversa que o servidor diz estar vazia some do aparelho', async () => {
    await store([say('a')]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked[0].reply([], { etag: '"e2"' });
    await advance();
    expect(chat.use.getState()).toMatchObject({ events: [], opening: [], loading: false });
    expect(disk.files.size).toBe(0);
  });

  test('com o app frio, a lista que chega depois do 304 não relê a conversa; com outro transcript, reinicia', async () => {
    await store([say('a')]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked[0].reply(null, { status: 304 });
    await advance();
    syncChatTranscripts([row]);
    await advance();
    expect(asked).toHaveLength(1);
    expect(ids(chat.use.getState().events)).toEqual(['a']);
    syncChatTranscripts([{ ...row, jsonl: '/b.jsonl' }]);
    await advance();
    expect(asked).toHaveLength(2);
    expect(asked[1].etag).toBeNull();
    expect(chat.use.getState().events).toEqual([]);
    expect(disk.files.size).toBe(0);
  });

  test('conversa longa: o 304 espera o arquivo inteiro', async () => {
    const events = many(TAIL_END + 5);
    await store(events);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance(10);
    expect(ids(chat.use.getState().opening)).toEqual(ids(events));
    asked[0].reply(null, { status: 304 });
    await advance();
    expect(ids(chat.use.getState().events)).toEqual(ids(events));
  });

  test('304 de arquivo com o começo estragado pede a conversa de novo, sem etag', async () => {
    await store(many(TAIL_END + 5));
    const kept = disk.files.get(PATH)!;
    disk.files.set(PATH, { ...kept, text: kept.text.replace('{"id":"e0"', '{"id":e0') });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance(10);
    expect(asked[0].etag).toBe('"e1"');
    expect(disk.files.size).toBe(0);
    asked[0].reply(null, { status: 304 });
    await advance();
    expect(asked[1].etag).toBeNull();
    asked[1].reply([say('n')]);
    await advance();
    expect(ids(chat.use.getState().events)).toEqual(['n']);
  });

  test('a chamada cortada da resposta não é completada com a do aparelho', async () => {
    const call = { kind: 'tool_use', tool_use_id: 't1' } as const;
    await store([say('a'), say('b', call)]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked[0].reply([say('a'), say('b', { ...call, lite: { result_lines: 9 } })], { etag: '"e2"' });
    await advance();
    expect(chat.use.getState().events[1].lite).toEqual({ result_lines: 9 });
  });

  test('os 40 mais novos entram no fim do que está guardado; sem nada em comum, tomam o lugar', async () => {
    _resetChatsForTests(0, 40);
    await store([say('a'), say('b'), say('c')]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    const small = asked.find((r) => r.limit === '40')!;
    small.reply([say('c'), say('d')]);
    await advance();
    expect(ids(chat.use.getState().opening)).toEqual(['a', 'b', 'c', 'd']);
    _resetChatsForTests(0, 40);
    asked = [];
    const again = chatStore('srv1', 'sess');
    again.retain();
    await advance();
    asked.find((r) => r.limit === '40')!.reply([say('z')]);
    await advance();
    expect(ids(again.use.getState().opening)).toEqual(['z']);
  });

  test('com os 40 na tela antes do disco, a conversa guardada sem nada em comum não entra por cima', async () => {
    _resetChatsForTests(0, 40);
    await store([say('a'), say('b')]);
    let arrive = () => {};
    disk.gate = new Promise((resolve) => { arrive = resolve; });
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked.find((r) => r.limit === '40')!.reply([say('z')]);
    await advance();
    arrive();
    await advance();
    expect(ids(chat.use.getState().opening)).toEqual(['z']);
  });

  test('sessão reaberta com o mesmo transcript aproveita o guardado e não relê', async () => {
    await store([say('a')]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked[0].reply(null, { status: 304 });
    await advance();
    syncChatTranscripts([{ ...row, lifecycle_id: 'v2' }]);
    await advance();
    expect(asked).toHaveLength(1);
    expect(ids(chat.use.getState().events)).toEqual(['a']);
  });

  test.each([['transcript', { jsonl: '/b.jsonl' }], ['vida', { jsonl: null, lifecycle_id: 'v2' }]])(
    'sessão com outro %s nem desenha o que está guardado', async (_name, extra) => {
      await store([say('a')]);
      syncChatTranscripts([{ ...row, ...extra }]);
      const chat = chatStore('srv1', 'sess');
      chat.retain();
      await advance();
      expect(chat.use.getState().opening).toEqual([]);
      expect(asked[0].etag).toBeNull();
      expect(disk.files.size).toBe(0);
    });

  test('a lista que chega depois do desenho e diz outro transcript tira a conversa da tela', async () => {
    await store([say('a')]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    expect(ids(chat.use.getState().opening)).toEqual(['a']);
    syncChatTranscripts([{ ...row, jsonl: '/b.jsonl' }]);
    expect(chat.use.getState().opening).toEqual([]);
    expect(disk.files.size).toBe(0);
    await advance();
    // A leitura antiga foi cortada: o 304 dela não traz a conversa de volta.
    asked[0].reply(null, { status: 304 });
    expect(asked[1].etag).toBeNull();
    asked[1].reply([say('nova')]);
    await advance();
    expect(ids(chat.use.getState().events)).toEqual(['nova']);
  });

  async function openWith(events: ChatEvent[], etag = '"e1"', cursor = 's:2') {
    syncChatTranscripts([row]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked.at(-1)!.reply(events, { etag, cursor });
    await advance();
    return chat;
  }

  test('a cauda aplicada é gravada depois, com o etag e o cursor da mesma resposta', async () => {
    await openWith([say('a')]);
    expect(disk.files.size).toBe(0);
    await advance(3_000);
    expect(header()).toMatchObject({ jsonl: '/s.jsonl', lifecycle_id: 'v1', key: 's', etag: '"e1"', cursor: 's:2', count: 1 });
  });

  test('a bolha da fila fica de fora, e sem ela o etag não vale', async () => {
    await openWith([say('a'), say('queued-q1', { kind: 'user_msg' })]);
    await advance(3_000);
    expect(header()).toMatchObject({ etag: null, cursor: null, count: 1 });
  });

  test('o app indo para o fundo grava na hora o que chegou ao vivo, sem o etag da resposta que não o trouxe', async () => {
    await openWith([say('a')]);
    streams[0].send('message', say('b'), 's:3');
    setChatsForeground(false);
    expect(ids((await saved('srv1', 'sess'))!)).toEqual(['a', 'b']);
    expect(header()).toMatchObject({ etag: null, cursor: null });
  });

  test('depois do reset só volta a gravar com o transcript novo', async () => {
    const chat = await openWith([say('a')]);
    await advance(3_000);
    expect(disk.files.size).toBe(1);
    streams[0].send('reset', {});
    expect(disk.files.size).toBe(0);
    await advance();
    asked.at(-1)!.reply([say('n')], { etag: '"e2"', cursor: 'b:1' });
    await advance(3_000);
    expect(ids(chat.use.getState().events)).toEqual(['n']);
    expect(disk.files.size).toBe(0);
    syncChatTranscripts([{ ...row, jsonl: '/b.jsonl' }]);
    await advance();
    asked.at(-1)!.reply([say('n')], { etag: '"e2"', cursor: 'b:1' });
    await advance(3_000);
    expect(header()).toMatchObject({ jsonl: '/b.jsonl', key: 'b', etag: '"e2"' });
  });

  test('com a lista na frente do reset, a conversa antiga não é gravada com o nome da nova', async () => {
    const chat = await openWith([say('a')]);
    syncChatTranscripts([{ ...row, jsonl: '/b.jsonl' }]);
    await advance();
    asked.at(-1)!.reply([say('a')], { etag: '"e1"', cursor: 's:2' });
    await advance(3_000);
    expect(ids(chat.use.getState().events)).toEqual(['a']);
    expect(disk.files.size).toBe(0);
    streams.at(-1)!.send('reset', {});
    await advance();
    asked.at(-1)!.reply([say('n')], { etag: '"e2"', cursor: 'b:1' });
    await advance(3_000);
    expect(header()).toMatchObject({ jsonl: '/b.jsonl', key: 'b', etag: '"e2"' });
  });

  test.each([
    ['Codex', '/h/rollout-2026-01-02T03-04-05-0199-uuid.jsonl', '0199-uuid', true],
    ['Kimi', '/h/session_1/agents/main/wire.jsonl', 'session_1', true],
    ['Antigravity', '/h/brain/c1/.system_generated/logs/transcript_full.jsonl', 'c1', true],
    ['Windows', 'C:\\h\\s1.jsonl', 's1', true],
    ['chave de outra conversa', '/h/s1.jsonl', 's2', false],
  ])('a chave do cursor confere com o caminho: %s', async (_name, jsonl, key, kept) => {
    syncChatTranscripts([{ ...row, jsonl }]);
    chatStore('srv1', 'sess').retain();
    await advance();
    asked[0].reply([say('a')], { etag: '"e1"', cursor: `${key}:2` });
    await advance(3_000);
    expect(disk.files.size).toBe(kept ? 1 : 0);
  });

  test('servidor que não manda o cursor não tem a conversa guardada', async () => {
    syncChatTranscripts([row]);
    chatStore('srv1', 'sess').retain();
    await advance();
    asked[0].reply([say('a')], { etag: '"e1"' });
    await advance(3_000);
    expect(disk.files.size).toBe(0);
  });

  test('cursor guardado que reenvia demais é largado e não volta ao disco', async () => {
    await store([say('a')]);
    syncChatTranscripts([row]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked[0].reply(null, { status: 304 });
    await advance();
    for (let i = 0; i <= 40; i++) streams[0].send('message', say(`r${i}`), `s:${3 + i}`);
    expect(streams[0].closed).toBe(true);
    // Guardado, o mesmo cursor pediria o reenvio de novo na próxima abertura.
    expect(disk.files.size).toBe(0);
    await advance();
    asked.at(-1)!.reply([say('fim')], { etag: '"e2"', cursor: 's:1' });
    await advance(3_000);
    expect(streams[1].url).not.toContain('last_event_id');
    expect(header()).toMatchObject({ etag: '"e2"', cursor: null });
  });

  test('sessão que não existe mais e nome reaproveitado apagam o que está guardado', async () => {
    await store([say('a')]);
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked[0].reply([], { status: 404 });
    await advance();
    expect(disk.files.size).toBe(0);
    _resetChatsForTests();
    await store([say('a')]);
    resetCreatedChat('srv1', 'sess');
    expect(disk.files.size).toBe(0);
  });

  test('sessão da bancada e sessão sem transcript não são gravadas', async () => {
    syncChatTranscripts([{ ...row, bench_env: 'x' }, { ...row, name: 'nova', jsonl: null }]);
    for (const name of ['sess', 'nova']) {
      chatStore('srv1', name).retain();
      await advance();
      asked.at(-1)!.reply([say('a')], { etag: '"e1"', cursor: 's:1' });
      await advance(3_000);
    }
    expect(disk.files.size).toBe(0);
  });

  test('apagar tudo não é desfeito pela conversa aberta', async () => {
    await openWith([say('a')]);
    chatTails.clearTails();
    await advance(3_000);
    setChatsForeground(false);
    expect(disk.files.size).toBe(0);
  });

  test('o toque começa a carga, e sem tela a conexão é solta', async () => {
    preopenChat('srv1', 'sess');
    await advance();
    asked[0].reply([say('a')]);
    await advance();
    expect(streams[0].closed).toBe(false);
    await advance(5_000);
    expect(streams[0].closed).toBe(true);
    preopenChat('fora', 'sess');
    await advance();
    expect(asked).toHaveLength(1);
  });

  test('a tela que abriu mantém a conversa depois do prazo do toque', async () => {
    preopenChat('srv1', 'sess');
    const chat = chatStore('srv1', 'sess');
    chat.retain();
    await advance();
    asked[0].reply([say('a')]);
    await advance(5_000);
    expect(streams[0].closed).toBe(false);
    expect(asked).toHaveLength(1);
  });
});
