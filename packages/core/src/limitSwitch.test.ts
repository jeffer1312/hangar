import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  getLimitSwitchConfigForServer,
  saveLimitSwitchConfigForServer,
  transferConversation,
  type LimitSwitchConfig,
} from './api';
import { configureApi, type EventSourceLike } from './apiEnv';
import { _limparEsfriamentoParaTestes } from './esfriamento';
import type { Server } from './servers';

const server: Server = { id: 's1', label: 'Casa', baseUrl: 'https://casa.test', token: 'tok-1' };

const sampleConfig: LimitSwitchConfig = {
  enabled: true,
  allow_cross_harness: true,
  harness_order: ['claude', 'antigravity', 'codex', 'kimi'],
  disabled_accounts: ['codex:/home/u/.codex-old'],
};

beforeEach(() => {
  _limparEsfriamentoParaTestes();
  configureApi({
    getBaseUrl: () => 'https://other.test',
    getToken: () => 'other-tok',
    onUnauthorized: () => {},
    origin: 'https://app.test',
    createEventSource: () => ({ addEventListener() {}, removeEventListener() {}, close() {}, onerror: null, onopen: null, readyState: 0 }) as unknown as EventSourceLike,
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  _limparEsfriamentoParaTestes();
});

describe('getLimitSwitchConfigForServer', () => {
  it('lê a configuração no servidor escolhido com autorização dele', async () => {
    const calls: Array<{ url: string; init?: RequestInit }> = [];
    const fetcher = (async (url: string, init?: RequestInit) => {
      calls.push({ url: String(url), init });
      return new Response(JSON.stringify(sampleConfig), { status: 200, headers: { 'content-type': 'application/json' } });
    }) as unknown as typeof fetch;

    const result = await getLimitSwitchConfigForServer(server, fetcher);
    expect(result).toEqual(sampleConfig);
    expect(calls).toHaveLength(1);
    expect(calls[0].url).toBe('https://casa.test/api/limit-switch/config');
    expect(new Headers(calls[0].init?.headers).get('Authorization')).toBe('Bearer tok-1');
  });

  it('devolve null para servidor antigo (404 sem código)', async () => {
    const fetcher = (async () => new Response('{"detail":"Not Found"}', {
      status: 404,
      headers: { 'content-type': 'application/json' },
    })) as unknown as typeof fetch;

    await expect(getLimitSwitchConfigForServer(server, fetcher)).resolves.toBeNull();
  });

  it('propaga erro em 404 com código ou 500', async () => {
    const withCode = (async () => new Response(JSON.stringify({ detail: { code: 'limit_switch_not_found' } }), {
      status: 404,
      headers: { 'content-type': 'application/json' },
    })) as unknown as typeof fetch;
    await expect(getLimitSwitchConfigForServer(server, withCode)).rejects.toThrow();

    const serverErr = (async () => new Response(JSON.stringify({ detail: 'boom' }), {
      status: 500,
      headers: { 'content-type': 'application/json' },
    })) as unknown as typeof fetch;
    await expect(getLimitSwitchConfigForServer(server, serverErr)).rejects.toThrow();
  });
});

describe('saveLimitSwitchConfigForServer', () => {
  it('envia PUT com o JSON completo e devolve a configuração salva', async () => {
    const calls: Array<{ url: string; init?: RequestInit }> = [];
    const fetcher = (async (url: string, init?: RequestInit) => {
      calls.push({ url: String(url), init });
      return new Response(JSON.stringify(sampleConfig), { status: 200, headers: { 'content-type': 'application/json' } });
    }) as unknown as typeof fetch;

    const saved = await saveLimitSwitchConfigForServer(server, sampleConfig, fetcher);
    expect(saved).toEqual(sampleConfig);
    expect(calls).toHaveLength(1);
    expect(calls[0].url).toBe('https://casa.test/api/limit-switch/config');
    expect(calls[0].init?.method).toBe('PUT');
    expect(JSON.parse(String(calls[0].init?.body))).toEqual(sampleConfig);
  });

  it('propaga erro de validação 422', async () => {
    const fetcher = (async () => new Response(JSON.stringify({ detail: 'ordem inválida' }), {
      status: 422,
      headers: { 'content-type': 'application/json' },
    })) as unknown as typeof fetch;

    await expect(saveLimitSwitchConfigForServer(server, sampleConfig, fetcher)).rejects.toThrow(/ordem inválida|422/);
  });
});

describe('transferConversation multi-harness e when_idle', () => {
  it('aceita resposta 202 com handoff pendente quando when_idle é true', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(JSON.stringify({
      pending: true,
      handoff: { state: 'waiting', provider: 'antigravity', model: 'gemini-4-neon-high', effort: null, account: 'antigravity:/home/u/.gemini' },
    }), { status: 202, headers: { 'content-type': 'application/json' } }));

    const result = await transferConversation('sess-1', {
      credential_id: 'antigravity:/home/u/.gemini',
      source_life: 'k:1',
      source_jsonl: '/tmp/a.jsonl',
      model: 'gemini-4-neon-high',
      effort: null,
      when_idle: true,
    }, server);

    expect(result).toEqual({
      pending: true,
      handoff: { state: 'waiting', provider: 'antigravity', model: 'gemini-4-neon-high', effort: null, account: 'antigravity:/home/u/.gemini' },
    });
    expect(fetchMock).toHaveBeenCalledOnce();
    expect(JSON.parse(String(fetchMock.mock.calls[0][1]?.body))).toEqual({
      credential_id: 'antigravity:/home/u/.gemini',
      source_life: 'k:1',
      source_jsonl: '/tmp/a.jsonl',
      model: 'gemini-4-neon-high',
      effort: null,
      when_idle: true,
    });
  });

  it('aceita resposta 200 para destino kimi', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(JSON.stringify({
      ok: true,
      provider: 'kimi',
      conta: 'kimi:moonshot',
      model: 'kimi-k2.5',
      effort: null,
      transfer_id: 'tr-1',
      images_omitted: true,
    }), { status: 200, headers: { 'content-type': 'application/json' } }));

    const result = await transferConversation('sess-1', {
      credential_id: 'kimi:moonshot',
      source_life: 'k:1',
      source_jsonl: '/tmp/a.jsonl',
      model: 'kimi-k2.5',
      effort: null,
    }, server);

    expect(result).toEqual({
      ok: true,
      provider: 'kimi',
      conta: 'kimi:moonshot',
      model: 'kimi-k2.5',
      effort: null,
      transfer_id: 'tr-1',
      images_omitted: true,
    });
  });
});
