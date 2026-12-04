import { afterEach, describe, expect, test, vi } from 'vitest';
import { raceWarmProbe, type WarmProbeAttempt } from './warmResumeProbe';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

afterEach(() => {
  vi.useRealTimers();
});

describe('raceWarmProbe', () => {
  test('resposta rápida na primeira tentativa não dispara a segunda', async () => {
    vi.useFakeTimers();
    const calls: WarmProbeAttempt[] = [];
    const run = vi.fn((attempt: WarmProbeAttempt) => {
      calls.push(attempt);
      return Promise.resolve('ok-1');
    });

    const result = await raceWarmProbe({ run, signal: new AbortController().signal, staggerMs: 600 });
    await vi.advanceTimersByTimeAsync(1_000);

    expect(result).toBe('ok-1');
    expect(calls).toHaveLength(1);
    expect(calls[0].freshSocket).toBe(false);
    expect(calls[0].headers).toBeUndefined();
  });

  test('socket meio aberto na primeira dispara segunda com Connection: close após stagger e aborta a primeira', async () => {
    vi.useFakeTimers();
    const first = deferred<string>();
    const second = deferred<string>();
    const calls: WarmProbeAttempt[] = [];
    const run = vi.fn((attempt: WarmProbeAttempt) => {
      calls.push(attempt);
      return calls.length === 1 ? first.promise : second.promise;
    });

    const pending = raceWarmProbe({ run, signal: new AbortController().signal, staggerMs: 600 });
    await vi.advanceTimersByTimeAsync(599);
    expect(calls).toHaveLength(1);

    await vi.advanceTimersByTimeAsync(1);
    expect(calls).toHaveLength(2);
    expect(calls[0].signal.aborted).toBe(false);
    expect(calls[1].freshSocket).toBe(true);
    expect(calls[1].headers).toEqual({ Connection: 'close', 'Cache-Control': 'no-cache' });

    second.resolve('ok-fresh');
    await expect(pending).resolves.toBe('ok-fresh');
    expect(calls[0].signal.aborted).toBe(true);
    expect(calls[1].signal.aborted).toBe(false);
  });

  test('link celular lento e saudável na primeira vence se responder antes da segunda e aborta a segunda', async () => {
    vi.useFakeTimers();
    const first = deferred<string>();
    const second = deferred<string>();
    const calls: WarmProbeAttempt[] = [];
    const run = vi.fn((attempt: WarmProbeAttempt) => {
      calls.push(attempt);
      return calls.length === 1 ? first.promise : second.promise;
    });

    const pending = raceWarmProbe({ run, signal: new AbortController().signal, staggerMs: 600 });
    await vi.advanceTimersByTimeAsync(600);
    expect(calls).toHaveLength(2);

    first.resolve('ok-slow-healthy');
    await expect(pending).resolves.toBe('ok-slow-healthy');
    expect(calls[0].signal.aborted).toBe(false);
    expect(calls[1].signal.aborted).toBe(true);
  });

  test('queda imediata da primeira dispara a segunda na hora, sem esperar stagger', async () => {
    vi.useFakeTimers();
    const first = deferred<string>();
    const second = deferred<string>();
    const calls: WarmProbeAttempt[] = [];
    const run = vi.fn((attempt: WarmProbeAttempt) => {
      calls.push(attempt);
      return calls.length === 1 ? first.promise : second.promise;
    });

    const pending = raceWarmProbe({ run, signal: new AbortController().signal, staggerMs: 600 });
    first.reject(new Error('ECONNRESET'));
    await Promise.resolve();
    await Promise.resolve();

    expect(calls).toHaveLength(2);
    expect(calls[1].freshSocket).toBe(true);

    second.resolve('ok-recovered');
    await expect(pending).resolves.toBe('ok-recovered');
  });

  test('rejeita quando ambas as tentativas falham', async () => {
    vi.useFakeTimers();
    const first = deferred<string>();
    const second = deferred<string>();
    const run = vi.fn()
      .mockImplementationOnce(() => first.promise)
      .mockImplementationOnce(() => second.promise);

    const pending = raceWarmProbe({ run, signal: new AbortController().signal, staggerMs: 600 });
    const caught = pending.catch((err) => err);

    first.reject(new Error('first-failed'));
    await Promise.resolve();
    await Promise.resolve();
    second.reject(new Error('second-failed'));

    const err = await caught;
    expect(err).toBeInstanceOf(Error);
    expect((err as Error).message).toBe('second-failed');
  });

  test('sinal externo abortado rejeita na hora mesmo se o transporte ignorar o aborto', async () => {
    vi.useFakeTimers();
    const outer = new AbortController();
    const timeoutReason = new DOMException('timed out', 'TimeoutError');
    const hung = deferred<string>();
    const calls: WarmProbeAttempt[] = [];
    const run = vi.fn((attempt: WarmProbeAttempt) => {
      calls.push(attempt);
      return hung.promise;
    });

    const pending = raceWarmProbe({ run, signal: outer.signal, staggerMs: 600 });
    const caught = pending.catch((err) => err);
    outer.abort(timeoutReason);
    await vi.advanceTimersByTimeAsync(1_000);

    expect(calls).toHaveLength(1);
    expect(calls[0].signal.aborted).toBe(true);
    expect(await caught).toBe(timeoutReason);
  });
});
