import { test, expect, vi, beforeEach, afterEach } from 'vitest';
import { configureApi, configureDiag, openEventStreamForServer } from '@hangar/core';
import { openingChat } from './chatOpen';

let ultimo: {
  url: string;
  opts: Record<string, unknown>;
  listeners: Record<string, Function[]>;
  close: ReturnType<typeof vi.fn>;
} | null = null;

vi.mock('react-native-sse', () => ({
  default: class {
    url: string;
    opts: Record<string, unknown>;
    listeners: Record<string, Function[]> = {};
    close = vi.fn();
    removeAllEventListeners = vi.fn(() => { this.listeners = {}; });
    constructor(url: string, opts: Record<string, unknown>) {
      this.url = url;
      this.opts = opts;
      ultimo = this as unknown as typeof ultimo;
    }
    addEventListener(t: string, f: Function) {
      (this.listeners[t] ??= []).push(f);
    }
    removeEventListener(t: string, f: Function) {
      this.listeners[t] = (this.listeners[t] ?? []).filter((listener) => listener !== f);
    }
  },
}));

import { createEventSource } from './sse';

function emitNative(type: string, event: unknown = {}) {
  // O transporte despacha uma cópia, mesmo se o handler fechar e remover os listeners.
  for (const listener of [...(ultimo!.listeners[type] ?? [])]) listener(event);
}

beforeEach(() => {
  vi.useRealTimers();
  ultimo = null;
});

afterEach(() => {
  configureDiag({ registrar: () => {}, novoReq: () => '' });
  vi.clearAllTimers();
  vi.useRealTimers();
});

test('reutiliza o ID do core na conexão e nos eventos sem gerar outro', () => {
  vi.useFakeTimers();
  const registrar = vi.fn();
  const novoReq = vi.fn(() => 'core-mobile-1');
  configureDiag({ registrar, novoReq });
  configureApi({ getBaseUrl: () => 'https://correlation.test', getToken: () => 'token-privado',
    origin: null, onUnauthorized() {}, createEventSource });
  const es = openEventStreamForServer({ id: 's', label: 'S', baseUrl: 'https://correlation.test', token: 'token-privado' }, 'sess', undefined, 'thread:42');
  const url = new URL(ultimo!.url);
  expect(novoReq).toHaveBeenCalledTimes(1);
  expect(url.searchParams.get('diag_req')).toBe('core-mobile-1');
  expect(url.searchParams.get('last_event_id')).toBe('thread:42');
  expect(url.searchParams.get('token')).toBe('token-privado');
  expect(registrar).toHaveBeenCalledWith(expect.objectContaining({ evento: 'sse.abrir', req: 'core-mobile-1' }), 'https://correlation.test');
  es.close();
});

test('fallback inclui o ID na URL e preserva os headers recebidos', () => {
  vi.useFakeTimers();
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'mobile-fallback' });
  const headers = { Authorization: 'Bearer privado' };
  const es = createEventSource('https://fallback.test/api/sessions/events', { withCredentials: false, headers });
  expect(new URL(ultimo!.url).searchParams.get('diag_req')).toBe('mobile-fallback');
  expect(ultimo!.opts.headers).toBe(headers);
  expect(registrar).toHaveBeenCalledWith(expect.objectContaining({ req: 'mobile-fallback' }), 'https://fallback.test');
  es.close();
});

test('registra queda, reconexão e primeiro quadro no destino original sem payload ou token', () => {
  vi.useFakeTimers();
  const registrar = vi.fn();
  let contador = 0;
  configureDiag({ registrar, novoReq: () => `req-${++contador}` });
  const endereco = 'https://privado.test/hangar/api/sessions/nome-privado/events';
  const primeiro = createEventSource(`${endereco}?token=segredo`, { withCredentials: false });
  primeiro.addEventListener('ping', () => {});
  let mock = ultimo!;
  mock.listeners.open[0]({});
  mock.listeners.ping[0]({ data: 'corpo privado' });
  mock.listeners.ping[0]({ data: 'corpo privado' });
  expect(registrar.mock.calls.filter(([e]) => e.evento === 'sse.conectou')).toHaveLength(1);
  mock.listeners.error[0]({ xhrStatus: 503, message: 'segredo https://privado.test' });
  primeiro.close();
  vi.advanceTimersByTime(1000);
  const segundo = createEventSource(`${endereco}?token=novo`, { withCredentials: false });
  segundo.addEventListener('ping', () => {});
  mock = ultimo!;
  mock.listeners.ping[0]({ data: 'corpo privado' });
  mock.listeners.ping[0]({ data: 'corpo privado' });
  expect(registrar).toHaveBeenCalledWith(expect.objectContaining({ evento: 'sse.caiu', codigo: '503' }), 'https://privado.test/hangar');
  expect(registrar).toHaveBeenCalledWith(expect.objectContaining({ evento: 'sse.reconectando', tentativa: 2 }), 'https://privado.test/hangar');
  expect(registrar).toHaveBeenCalledWith(expect.objectContaining({ evento: 'sse.voltou', ms: 1000 }), 'https://privado.test/hangar');
  expect(registrar.mock.calls.filter(([e]) => e.evento === 'sse.voltou')).toHaveLength(1);
  expect(JSON.stringify(registrar.mock.calls.map(([e]) => e))).not.toMatch(/segredo|novo|privado|https:/);
  segundo.close();
});

test('conversa aberta registra chat.opened com o tempo até o primeiro quadro, e a lista não', () => {
  vi.useFakeTimers();
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'req-chat' });
  const source = createEventSource('https://chat-aberto.test/api/sessions/events', { withCredentials: false });
  source.addEventListener('ping', () => {});
  ultimo!.listeners.ping[0]({ data: '' });
  const fields = { provider: 'codex', surface: 'headless', route: 'rede_local', history: 12, cache: 'warm' } as const;
  const chat = openingChat(fields, () => createEventSource('https://chat-aberto.test/api/sessions/nome-privado/events', { withCredentials: false }));
  chat.addEventListener('ping', () => {});
  vi.advanceTimersByTime(700);
  ultimo!.listeners.ping[0]({ data: '' });
  ultimo!.listeners.ping[0]({ data: '' });
  const opened = registrar.mock.calls.filter(([e]) => e.evento === 'chat.opened');
  expect(opened).toEqual([[expect.objectContaining({ ms: 700, ...fields }), 'https://chat-aberto.test']]);
  expect(JSON.stringify(opened)).not.toContain('nome-privado');
  // Os campos valem só para a conexão aberta dentro do `openingChat`.
  const other = createEventSource('https://chat-aberto.test/api/sessions/outra/events', { withCredentials: false });
  other.addEventListener('ping', () => {});
  ultimo!.listeners.ping[0]({ data: '' });
  expect(registrar.mock.calls.filter(([e]) => e.evento === 'chat.opened').at(-1)![0]).not.toHaveProperty('provider');
  source.close(); chat.close(); other.close();
});

test('registra silêncio de 25s sem tratar fechamento voluntário como falha', () => {
  vi.useFakeTimers();
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'req-timeout' });
  const es = createEventSource('https://silencio.test/api/sessions/events?token=segredo', { withCredentials: false });
  ultimo!.listeners.open[0]({});
  vi.advanceTimersByTime(25000);
  expect(registrar).toHaveBeenCalledWith(expect.objectContaining({ evento: 'sse.caiu', codigo: 'silencio', ms: 25000 }), 'https://silencio.test');
  registrar.mockClear();
  es.close();
  expect(registrar).not.toHaveBeenCalled();
});

test('repassa data e lastEventId ao listener e não manda timeout de teto', () => {
  const es = createEventSource('http://x/api/sessions/a/events?token=t', { withCredentials: false });
  const got: { data: string; lastEventId?: string }[] = [];
  es.addEventListener('message', (e) => got.push(e));
  const mock = ultimo as unknown as { listeners: Record<string, Function[]>; opts: Record<string, unknown> };
  mock.listeners.message[0]({ data: '{"a":1}', lastEventId: 'x:1' });
  expect(got[0]).toEqual({ data: '{"a":1}', lastEventId: 'x:1' });
  expect(mock.opts.timeout).toBeUndefined();
});

test('conecta sem a espera que a lib põe por padrão antes de cada conexão', () => {
  const es = createEventSource('http://x/api/sessions/a/events?token=t', { withCredentials: false });
  expect(ultimo!.opts.timeoutBeforeConnection).toBe(0);
  es.close();
});

test.each(['plugin_ui', 'plugin_ui_delta', 'preview_delta', 'pensamento_delta', 'ferramenta_delta'])('evento %s normaliza payload e rearma o watchdog', (type) => {
  vi.useFakeTimers();
  const es = createEventSource('http://x/api/sessions/a/events?token=t', { withCredentials: false });
  const listener = vi.fn();
  es.addEventListener(type, listener);
  emitNative('open');
  vi.advanceTimersByTime(20000);
  emitNative(type, { data: '{"panes":[]}', lastEventId: null });
  expect(listener).toHaveBeenCalledWith({ data: '{"panes":[]}', lastEventId: undefined });
  vi.advanceTimersByTime(20000);
  expect(ultimo!.close).not.toHaveBeenCalled();
  es.close();
});

test('watchdog não fecha com ping a cada 10s por 60s', () => {
  vi.useFakeTimers();
  ultimo = null;
  const es2 = createEventSource('http://x/api/sessions/b/events?token=t', { withCredentials: false });
  const mock2 = ultimo as unknown as {
    listeners: Record<string, Function[]>;
    close: ReturnType<typeof vi.fn>;
  };
  const handler = vi.fn();
  es2.addEventListener('message', handler);
  mock2.listeners.open[0]({});
  for (let i = 0; i < 6; i++) {
    vi.advanceTimersByTime(10_000);
    // simula ping do backend como message (rearma via wrap)
    mock2.listeners.message[0]({ data: 'ping', lastEventId: `id-${i}` });
  }
  expect(mock2.close).not.toHaveBeenCalled();
  vi.useRealTimers();
});

test('ask_question chega como {data,lastEventId} e rearma watchdog como ping', () => {
  vi.useFakeTimers();
  ultimo = null;
  const es = createEventSource('http://x/api/sessions/a/events?token=t', { withCredentials: false });
  const got: { data: string; lastEventId?: string }[] = [];
  es.addEventListener('ask_question', (e) => got.push(e));
  const mock = ultimo as unknown as {
    listeners: Record<string, Function[]>;
    close: ReturnType<typeof vi.fn>;
  };
  const onErr = vi.fn();
  es.onerror = onErr;
  mock.listeners.open[0]({});
  // manda ask_question a cada 10s por 60s — watchdog não pode fechar
  for (let i = 0; i < 6; i++) {
    vi.advanceTimersByTime(10_000);
    mock.listeners.ask_question[0]({ data: '{"questions":[]}', lastEventId: `id-${i}` });
  }
  expect(got).toHaveLength(6);
  expect(got[0]).toEqual({ data: '{"questions":[]}', lastEventId: 'id-0' });
  expect(mock.close).not.toHaveBeenCalled();
  expect(onErr).not.toHaveBeenCalled();
  vi.useRealTimers();
});

test('watchdog fecha após 25s de silêncio e avisa onerror com type timeout', () => {
  vi.useFakeTimers();
  const es = createEventSource('http://x/api/sessions/a/events?token=t', { withCredentials: false });
  const mock = ultimo as unknown as {
    listeners: Record<string, Function[]>;
    close: ReturnType<typeof vi.fn>;
  };
  const onErr = vi.fn();
  es.onerror = onErr;
  // open rearma para 25s
  mock.listeners.open[0]({});
  expect(mock.close).not.toHaveBeenCalled();
  expect(onErr).not.toHaveBeenCalled();
  vi.advanceTimersByTime(25_000);
  expect(mock.close).toHaveBeenCalledTimes(1);
  expect(onErr).toHaveBeenCalledWith({ type: 'timeout' });
  vi.advanceTimersByTime(60_000);
  expect(onErr).toHaveBeenCalledTimes(1);
  vi.useRealTimers();
});

test.each([401, 403, 404, 408, 429, 503, 0])('repassa HTTP %i mesmo quando fecha por recusa', (xhrStatus) => {
  vi.useFakeTimers();
  const es = createEventSource('http://x/api/sessions/http/events', { withCredentials: false });
  const onError = vi.fn();
  es.onerror = onError;
  const error = { type: 'error', xhrStatus };
  emitNative('error', error);
  expect(onError).toHaveBeenCalledTimes(1);
  expect(onError).toHaveBeenCalledWith(error);
  expect(es.readyState).toBe([401, 403, 404].includes(xhrStatus) ? 2 : 0);
  es.close();
});

test('fechamento natural avisa uma vez e desarma o watchdog; fechar voluntariamente não avisa', () => {
  vi.useFakeTimers();
  const es = createEventSource('http://x/api/sessions/close/events', { withCredentials: false });
  const onError = vi.fn();
  es.onerror = onError;
  emitNative('open');
  emitNative('close');
  expect(es.readyState).toBe(2);
  expect(onError).toHaveBeenCalledTimes(1);
  expect(onError).toHaveBeenCalledWith({ type: 'close' });
  vi.advanceTimersByTime(60_000);
  expect(onError).toHaveBeenCalledTimes(1);
  es.close();
  expect(onError).toHaveBeenCalledTimes(1);

  const voluntary = createEventSource('http://x/api/sessions/voluntary/events', { withCredentials: false });
  voluntary.onerror = onError;
  emitNative('open');
  voluntary.close();
  emitNative('close');
  vi.advanceTimersByTime(60_000);
  expect(onError).toHaveBeenCalledTimes(1);
});

test('onerror substitui e remove o consumidor sem acumular handlers nativos', () => {
  vi.useFakeTimers();
  const es = createEventSource('http://x/api/sessions/handlers/events', { withCredentials: false });
  const first = vi.fn();
  const second = vi.fn();
  es.onerror = first;
  es.onerror = second;
  emitNative('error', { type: 'error', xhrStatus: 503 });
  expect(first).not.toHaveBeenCalled();
  expect(second).toHaveBeenCalledTimes(1);
  es.onerror = null;
  emitNative('error', { type: 'error', xhrStatus: 503 });
  expect(second).toHaveBeenCalledTimes(1);
  es.close();
});

// Avança 30s simulando pings intermediários para o watchdog de 25s não fechar o stream saudável.
function advanceAlive30s() {
  vi.advanceTimersByTime(15_000);
  emitNative('ping', { data: '' });
  vi.advanceTimersByTime(15_000);
}

test('gira a conexão por volume acumulado preservando Last-Event-ID e ouvintes sem registrar queda', () => {
  vi.useFakeTimers();
  const registrar = vi.fn();
  configureDiag({ registrar, novoReq: () => 'req-rotate' });
  const headers = { Authorization: 'Bearer token' };
  const es = createEventSource('https://rotate.test/api/sessions/a/events', { withCredentials: false, headers });
  const first = ultimo!;
  const onOpen = vi.fn();
  const onError = vi.fn();
  const got: { data: string; lastEventId?: string }[] = [];
  es.onopen = onOpen;
  es.onerror = onError;
  es.addEventListener('ping', () => {});
  es.addEventListener('message', (e) => got.push(e));
  emitNative('open');
  expect(onOpen).toHaveBeenCalledTimes(1);

  const chunk = 'x'.repeat(800_000);
  // Antes da janela mínima de 30s não gira, mesmo acima do teto.
  emitNative('message', { data: chunk, lastEventId: 'stem:10' });
  emitNative('message', { data: chunk, lastEventId: 'stem:20' });
  expect(ultimo).toBe(first);
  expect(first.close).not.toHaveBeenCalled();

  // Passada a janela mínima, o quadro seguinte gira a conexão silenciosamente.
  advanceAlive30s();
  emitNative('message', { data: 'ok', lastEventId: 'stem:30' });
  expect(ultimo).not.toBe(first);
  expect(first.close).toHaveBeenCalledTimes(1);
  expect(ultimo!.opts.headers).toEqual({ Authorization: 'Bearer token', 'Last-Event-ID': 'stem:30' });
  expect(onError).not.toHaveBeenCalled();
  expect(registrar.mock.calls.filter(([e]) => e.evento === 'sse.caiu')).toHaveLength(0);

  // Ouvintes e onopen seguem funcionando na nova instância.
  emitNative('open');
  expect(onOpen).toHaveBeenCalledTimes(2);
  emitNative('message', { data: 'depois', lastEventId: 'stem:40' });
  expect(got.at(-1)).toEqual({ data: 'depois', lastEventId: 'stem:40' });
  es.close();
});

test('rotação por volume também cobre eventos crus como a lista de sessões', () => {
  vi.useFakeTimers();
  const es = createEventSource('https://rotate.test/api/sessions/events', { withCredentials: false });
  const first = ultimo!;
  const seen: unknown[] = [];
  es.addEventListener('ping', () => {});
  es.addEventListener('sessions', (e) => seen.push(e));
  emitNative('open');
  advanceAlive30s();
  emitNative('sessions', { data: 's'.repeat(1_600_000) });
  expect(ultimo).not.toBe(first);
  expect(first.close).toHaveBeenCalledTimes(1);
  emitNative('sessions', { data: '[]' });
  expect(seen).toHaveLength(2);
  es.close();
});

test('múltiplos ouvintes no mesmo tipo não duplicam contagem, recebem o quadro antes da rotação e close() no 1º para o 2º sem rearmar watchdog', () => {
  vi.useFakeTimers();
  const es = createEventSource('https://multi.test/api/sessions/a/events', {
    withCredentials: false,
    headers: { 'last-event-id': 'antigo:1', Authorization: 'Bearer ok' },
  });
  const first = ultimo!;
  const calls: string[] = [];
  const onError = vi.fn();
  es.onerror = onError;
  es.addEventListener('ping', () => {});
  es.addEventListener('state', () => calls.push('first'));
  es.addEventListener('state', () => calls.push('second'));
  emitNative('open');
  advanceAlive30s();

  // 900k com dois ouvintes não chega a 1,5 MB se contado uma única vez.
  emitNative('state', { data: 'a'.repeat(900_000), lastEventId: 'novo:2' });
  expect(ultimo).toBe(first);
  expect(calls).toEqual(['first', 'second']);

  // Outro 700k passa do teto: ambos os ouvintes recebem o quadro antes da rotação, e o header substitui last-event-id.
  emitNative('state', { data: 'b'.repeat(700_000), lastEventId: 'novo:3' });
  expect(calls).toEqual(['first', 'second', 'first', 'second']);
  expect(ultimo).not.toBe(first);
  expect(ultimo!.opts.headers).toEqual({ Authorization: 'Bearer ok', 'Last-Event-ID': 'novo:3' });

  // Reset limpa o cursor antes de nova rotação (inclusive qualquer last-event-id original).
  const second = ultimo!;
  emitNative('open');
  es.addEventListener('reset', () => {});
  advanceAlive30s();
  emitNative('reset', { data: 'r'.repeat(1_600_000) });
  expect(ultimo).not.toBe(second);
  expect(ultimo!.opts.headers).toEqual({ Authorization: 'Bearer ok' });

  // Fechar dentro do 1º ouvinte impede o 2º de rodar e não rearma o watchdog.
  let closedSecondRan = false;
  es.addEventListener('message', () => es.close());
  es.addEventListener('message', () => { closedSecondRan = true; });
  emitNative('message', { data: 'bye' });
  expect(closedSecondRan).toBe(false);
  vi.advanceTimersByTime(60_000);
  expect(onError).not.toHaveBeenCalled();
});
