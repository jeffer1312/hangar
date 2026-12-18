import { beforeEach, describe, expect, it, vi } from 'vitest';

const backing = vi.hoisted(() => new Map<string, string | boolean>());
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({
    getString: (k: string) => backing.get(k) as string | undefined,
    getBoolean: (k: string) => backing.get(k) as boolean | undefined,
    set: (k: string, v: string | boolean) => { backing.set(k, v); },
    remove: (k: string) => { backing.delete(k); },
  }),
}));

import { _resetRecentsForTests, useSettingsRecents } from './settingsRecents';

beforeEach(() => {
  backing.clear();
  _resetRecentsForTests();
});

describe('useSettingsRecents', () => {
  it('grava páginas recentes deduplicando no topo e respeitando o limite de 4', () => {
    const store = useSettingsRecents.getState();
    store.record('general');
    store.record('appearance');
    store.record('memory');
    store.record('accounts');
    store.record('servers');
    expect(useSettingsRecents.getState().recents).toEqual(['servers', 'accounts', 'memory', 'appearance']);

    store.record('memory');
    expect(useSettingsRecents.getState().recents).toEqual(['memory', 'servers', 'accounts', 'appearance']);
  });

  it('tolera JSON corrompido no MMKV e rejeita propriedades herdadas como toString', async () => {
    backing.set('settings.recentPages', '{json-quebrado');
    vi.resetModules();
    let fresh = await import('./settingsRecents');
    expect(fresh.useSettingsRecents.getState().recents).toEqual([]);

    backing.set('settings.recentPages', JSON.stringify(['toString', 'constructor', 'memory', 'accounts']));
    vi.resetModules();
    fresh = await import('./settingsRecents');
    expect(fresh.useSettingsRecents.getState().recents).toEqual(['memory', 'accounts']);
  });
});
