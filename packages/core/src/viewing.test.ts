import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Server } from './servers';
import { VIEWING_EVERY_MS, startViewing } from './viewing';

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

const server = {} as Server;

it('avisa ao abrir, repete enquanto aberta e avisa a saída', async () => {
  const send = vi.fn((_body: { device: string; session: string | null; leaving?: true }) => Promise.resolve());
  const stop = startViewing(server, 'coord', send);
  await vi.advanceTimersByTimeAsync(VIEWING_EVERY_MS);
  expect(send.mock.calls.map(([b]) => b.session)).toEqual(['coord', 'coord']);
  stop();
  await vi.advanceTimersByTimeAsync(VIEWING_EVERY_MS * 2);
  expect(send).toHaveBeenCalledTimes(3);
  expect(send.mock.calls[2]![0]).toMatchObject({ session: null, leaving: true, device: send.mock.calls[0]![0].device });
});

it('a saída espera o aviso que ainda não voltou', async () => {
  let done = () => {};
  const send = vi.fn((body: { leaving?: true }) => (body.leaving ? Promise.resolve() : new Promise<void>((ok) => { done = ok; })));
  const stop = startViewing(server, 'coord', send);
  stop();
  await vi.advanceTimersByTimeAsync(0);
  expect(send).toHaveBeenCalledTimes(1);
  done();
  await vi.advanceTimersByTimeAsync(0);
  expect(send.mock.calls[1]![0]).toMatchObject({ leaving: true });
});

it('servidor sem o recurso não é chamado de novo', async () => {
  const send = vi.fn(() => Promise.reject(Object.assign(new Error('x'), { status: 404 })));
  startViewing(server, 'coord', send);
  await vi.advanceTimersByTimeAsync(VIEWING_EVERY_MS * 3);
  expect(send).toHaveBeenCalledTimes(1);
});
