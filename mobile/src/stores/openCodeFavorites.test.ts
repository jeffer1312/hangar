import { beforeEach, expect, it, vi } from 'vitest';

const device = new Map<string, string>();
vi.mock('./prefs', () => ({ prefs: { getString: (key: string) => device.get(key), set: (key: string, value: string) => void device.set(key, value) } }));

const open = async () => {
  vi.resetModules();
  return (await import('./openCodeFavorites')).useOpenCodeFavorites;
};
beforeEach(() => device.clear());

it('o favorito volta na próxima abertura, e tirar a estrela também', async () => {
  (await open()).getState().toggle('kimi/k3');
  const second = await open();
  expect([...second.getState().ids]).toEqual(['kimi/k3']);
  second.getState().toggle('kimi/k3');
  expect([...(await open()).getState().ids]).toEqual([]);
});

it('registro estragado no aparelho abre sem favoritos', async () => {
  (await open()).getState().toggle('kimi/k3');
  for (const key of device.keys()) device.set(key, '{quebrado');
  expect([...(await open()).getState().ids]).toEqual([]);
});
