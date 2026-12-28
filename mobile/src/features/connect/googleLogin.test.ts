import { createHash } from 'node:crypto';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const vault = vi.hoisted(() => new Map<string, string>());
vi.mock('expo-secure-store', () => ({
  getItemAsync: async (key: string) => vault.get(key) ?? null,
  setItemAsync: async (key: string, value: string) => { vault.set(key, value); },
  deleteItemAsync: async (key: string) => { vault.delete(key); },
}));

import { newGooglePair, savePendingGoogle, takePendingGoogle } from './googleLogin';

beforeEach(() => { vault.clear(); vi.useFakeTimers({ toFake: ['Date'] }); vi.setSystemTime(new Date('2026-11-07T12:00:00Z')); });
afterEach(() => { vi.useRealTimers(); });

it('o desafio é o SHA-256 do segredo em base64url, e cada pedido tem o seu', () => {
  const pair = newGooglePair();
  expect(pair.challenge).toBe(createHash('sha256').update(pair.verifier).digest('base64url'));
  expect(pair.verifier.length).toBeGreaterThanOrEqual(43);
  expect(newGooglePair().verifier).not.toBe(pair.verifier);
});

it('o segredo guardado sai uma vez só', async () => {
  await savePendingGoogle({ verifier: 'fixture-verifier' });
  expect(await Promise.all([takePendingGoogle(), takePendingGoogle()])).toEqual([{ verifier: 'fixture-verifier' }, null]);
});

it('o pedido de vínculo volta com a conta dele', async () => {
  await savePendingGoogle({ verifier: 'fixture-verifier', link: 'acme' });
  expect(await takePendingGoogle()).toEqual({ verifier: 'fixture-verifier', link: 'acme' });
});

it('depois de dez minutos o pedido não vale mais', async () => {
  await savePendingGoogle({ verifier: 'fixture-verifier' });
  vi.setSystemTime(Date.now() + 10 * 60_000);
  expect(await takePendingGoogle()).toBeNull();
  expect(vault.size).toBe(0);
});
