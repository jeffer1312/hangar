import { afterEach, describe, expect, test, vi } from 'vitest';
import {
  _resetHttpFetchForTests,
  createHttpFetch,
  installHttpFetch,
  warmAndroidNetwork,
} from './httpFetch';
import { DEMO_BASE_URL, installDemoFetch } from './demo';

const originalFetch = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = originalFetch;
  _resetHttpFetchForTests();
});

describe('createHttpFetch', () => {
  test('roteia http e https pelo expoFetch com credentials omit por padrão', async () => {
    const baseFetch = vi.fn<typeof fetch>();
    const expoFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response('ok'));
    const wrapped = createHttpFetch({ baseFetch, expoFetch, platform: 'android' });

    await wrapped('https://pc1.example/api/sessions', { headers: { Authorization: 'Bearer x' } });
    await wrapped('http://192.168.1.5:8765/api/sessions');

    expect(baseFetch).not.toHaveBeenCalled();
    expect(expoFetch).toHaveBeenCalledTimes(2);
    expect(expoFetch).toHaveBeenNthCalledWith(1, 'https://pc1.example/api/sessions', {
      headers: { Authorization: 'Bearer x' },
      credentials: 'omit',
    });
    expect(expoFetch).toHaveBeenNthCalledWith(2, 'http://192.168.1.5:8765/api/sessions', {
      credentials: 'omit',
    });
  });

  test('no-store nunca repete o endereço; sem ele o endereço fica igual', async () => {
    const expoFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response('ok'));
    const wrapped = createHttpFetch({ baseFetch: vi.fn<typeof fetch>(), expoFetch, platform: 'ios' });
    const url = 'https://pc1.example/api/sessions/s/history?limit=400';

    await wrapped(url, { cache: 'no-store' });
    await wrapped(url, { cache: 'no-store' });
    await wrapped(url);

    const sent = expoFetch.mock.calls.map(([input]) => String(input));
    expect(new Set(sent).size).toBe(3);
    expect(sent.map((s) => new URL(s).searchParams.get('limit'))).toEqual(['400', '400', '400']);
    expect(sent[2]).toBe(url);
  });

  test('no-store não muda o endereço de quem envia nem do Android, que revalida sozinho', async () => {
    const expoFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response('ok'));
    const url = 'https://pc1.example/api/sessions/s/history';
    await createHttpFetch({ baseFetch: vi.fn<typeof fetch>(), expoFetch, platform: 'ios' })(url, { cache: 'no-store', method: 'POST' });
    await createHttpFetch({ baseFetch: vi.fn<typeof fetch>(), expoFetch, platform: 'android' })(url, { cache: 'no-store' });
    expect(expoFetch.mock.calls.map(([input]) => input)).toEqual([url, url]);
  });

  test('preserva credentials explícito no init', async () => {
    const baseFetch = vi.fn<typeof fetch>();
    const expoFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response('ok'));
    const wrapped = createHttpFetch({ baseFetch, expoFetch, platform: 'ios' });

    await wrapped('https://pc1.example/api/sessions', { credentials: 'include' });

    expect(expoFetch).toHaveBeenCalledWith('https://pc1.example/api/sessions', {
      credentials: 'include',
    });
  });

  test('mantém file://, content:// e data: no fetch original (áudio do ditado)', async () => {
    const baseFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response('blob'));
    const expoFetch = vi.fn<typeof fetch>();
    const wrapped = createHttpFetch({ baseFetch, expoFetch, platform: 'android' });

    await wrapped('file:///tmp/audio.m4a');
    await wrapped('content://media/audio/1');
    await wrapped('data:text/plain;base64,aGk=');

    expect(expoFetch).not.toHaveBeenCalled();
    expect(baseFetch).toHaveBeenCalledTimes(3);
  });

  test('aceita URL e Request como entrada', async () => {
    const baseFetch = vi.fn<typeof fetch>();
    const expoFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response('ok'));
    const wrapped = createHttpFetch({ baseFetch, expoFetch, platform: 'android' });

    await wrapped(new URL('https://pc1.example/api/status'));
    await wrapped(new Request('https://pc1.example/api/uso'));

    expect(expoFetch).toHaveBeenCalledTimes(2);
    expect(expoFetch.mock.calls[0]?.[1]).toMatchObject({ credentials: 'omit' });
    expect(expoFetch.mock.calls[1]?.[1]).toMatchObject({ credentials: 'omit' });
  });

  test('cai no baseFetch quando expoFetch está indisponível', async () => {
    const baseFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response('ok'));
    const wrapped = createHttpFetch({ baseFetch, expoFetch: null, platform: 'android' });

    await wrapped('https://pc1.example/api/sessions');

    expect(baseFetch).toHaveBeenCalledWith('https://pc1.example/api/sessions');
  });

  test('normaliza FetchError de aborto do expo/fetch para AbortError', async () => {
    const ctrl = new AbortController();
    const expoFetch = vi.fn<typeof fetch>().mockImplementation(async (_url, init) => {
      ctrl.abort();
      expect(init?.signal?.aborted).toBe(true);
      throw new Error('The operation was aborted.');
    });
    const wrapped = createHttpFetch({ baseFetch: vi.fn<typeof fetch>(), expoFetch, platform: 'android' });

    const err = await wrapped('https://pc1.example/api/sessions', { signal: ctrl.signal }).catch((e) => e);
    expect(err).toBeInstanceOf(Error);
    expect((err as Error).name).toBe('AbortError');
  });

  test('preserva TimeoutError em signal.reason quando expo/fetch rejeita com FetchError genérico', async () => {
    const ctrl = new AbortController();
    const timeoutReason = new DOMException('timed out', 'TimeoutError');
    const expoFetch = vi.fn<typeof fetch>().mockImplementation(async () => {
      ctrl.abort(timeoutReason);
      throw new Error('FetchError generic');
    });
    const wrapped = createHttpFetch({ baseFetch: vi.fn<typeof fetch>(), expoFetch, platform: 'ios' });

    const err = await wrapped('https://pc1.example/api/sessions', { signal: ctrl.signal }).catch((e) => e);
    expect(err).toBe(timeoutReason);
    expect((err as Error).name).toBe('TimeoutError');
  });
});

describe('warmAndroidNetwork', () => {
  test('dispara uma única requisição RFC 2606 no Android e ignora rejeição', async () => {
    const baseFetch = vi.fn<typeof fetch>().mockRejectedValue(new Error('dns failed'));

    warmAndroidNetwork({ baseFetch, platform: 'android' });
    warmAndroidNetwork({ baseFetch, platform: 'android' });
    await Promise.resolve();

    expect(baseFetch).toHaveBeenCalledTimes(1);
    expect(baseFetch).toHaveBeenCalledWith('https://warmup.invalid', { method: 'HEAD' });
  });

  test('não dispara warmup fora do Android', () => {
    const baseFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response(''));

    warmAndroidNetwork({ baseFetch, platform: 'ios' });
    warmAndroidNetwork({ baseFetch, platform: 'web' });

    expect(baseFetch).not.toHaveBeenCalled();
  });
});

describe('installHttpFetch', () => {
  test('é idempotente e compõe com installDemoFetch', async () => {
    const baseFetch = vi.fn<typeof fetch>();
    const expoFetch = vi.fn<typeof fetch>().mockResolvedValue(new Response('rede'));
    globalThis.fetch = baseFetch;

    installHttpFetch({ expoFetch, platform: 'android' });
    const afterFirst = globalThis.fetch;
    installHttpFetch({ expoFetch, platform: 'android' });
    expect(globalThis.fetch).toBe(afterFirst);

    installDemoFetch();

    const demo = await fetch(`${DEMO_BASE_URL}/api/sessions`);
    expect(demo.status).toBe(200);
    expect(expoFetch).not.toHaveBeenCalled();

    const real = await fetch('https://pc1.example/api/status');
    expect(await real.text()).toBe('rede');
    expect(expoFetch).toHaveBeenCalledTimes(1);
    expect(expoFetch).toHaveBeenCalledWith('https://pc1.example/api/status', { credentials: 'omit' });
  });
});
