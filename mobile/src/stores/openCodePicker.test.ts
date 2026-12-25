import { beforeEach, expect, it, vi } from 'vitest';

const device = new Map<string, string>();
vi.mock('./prefs', () => ({ prefs: { getString: (key: string) => device.get(key), set: (key: string, value: string) => void device.set(key, value) } }));

const open = async () => {
  vi.resetModules();
  return (await import('./openCodePicker')).useOpenCodePicker;
};
beforeEach(() => device.clear());

it('o filtro e os últimos modelos voltam na próxima abertura, o mais novo antes e sem repetir', async () => {
  const first = (await open()).getState();
  first.setFilter('opencode-go');
  first.record('go/a');
  first.record('go/b');
  first.record('go/a');
  expect((await open()).getState()).toMatchObject({ filter: 'opencode-go', recents: ['go/a', 'go/b'] });
});

it('registro estragado no aparelho abre em todos, sem recentes', async () => {
  (await open()).getState().record('go/a');
  for (const key of device.keys()) device.set(key, '{quebrado');
  expect((await open()).getState()).toMatchObject({ filter: 'all', recents: [] });
});
