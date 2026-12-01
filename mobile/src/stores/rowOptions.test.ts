import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ROW_OPTIONS } from '@hangar/core';

const mem = new Map<string, boolean>();
vi.mock('./prefs', () => ({ prefs: {
  getBoolean: (k: string) => mem.get(k),
  set: (k: string, v: boolean) => void mem.set(k, v),
} }));

describe('melhorias da lista', () => {
  beforeEach(() => { mem.clear(); vi.resetModules(); });

  it('as nove nascem desligadas', async () => {
    const { useRowOptions } = await import('./rowOptions');
    expect(Object.keys(useRowOptions.getState().options).sort()).toEqual([...ROW_OPTIONS].sort());
    expect(Object.values(useRowOptions.getState().options).every((on) => on === false)).toBe(true);
  });

  it('a escolha fica gravada no aparelho e volta na próxima abertura', async () => {
    const { useRowOptions } = await import('./rowOptions');
    useRowOptions.getState().setOption('group_colors', true);
    expect(mem.get('lista.rowOption.group_colors')).toBe(true);
    vi.resetModules();
    const { useRowOptions: again } = await import('./rowOptions');
    expect(again.getState().options).toMatchObject({ group_colors: true, current_tool: false });
  });

  it('Ligar tudo liga e grava as nove', async () => {
    const { useRowOptions } = await import('./rowOptions');
    useRowOptions.getState().enableAll();
    expect(Object.values(useRowOptions.getState().options).every(Boolean)).toBe(true);
    expect(ROW_OPTIONS.every((o) => mem.get(`lista.rowOption.${o}`) === true)).toBe(true);
  });
});
