import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from '../paraglide/messages';
import {
  _reloadModsCelularForTests,
  itemModsCelular,
  modsCelular,
  modsNaTela,
  rotuloModsCelular,
} from './modsCelular.svelte';

function fakeStorage(initial: Record<string, string> = {}) {
  const store = new Map<string, string>(Object.entries(initial));
  return {
    store,
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => { store.set(k, v); },
    removeItem: (k: string) => { store.delete(k); },
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  _reloadModsCelularForTests();
});

describe('preferência do aparelho', () => {
  it('sem chave salva, a interface dos mods vem oculta no celular e aparece no desktop', () => {
    vi.stubGlobal('localStorage', fakeStorage());
    _reloadModsCelularForTests();
    expect(modsCelular.ligado).toBe(false);
    expect(modsNaTela(false, modsCelular.ligado)).toBe(false);
    expect(modsNaTela(true, modsCelular.ligado)).toBe(true);
  });

  it("'1' salvo liga; '0' salvo desliga", () => {
    vi.stubGlobal('localStorage', fakeStorage({ cp_mods_celular: '1' }));
    _reloadModsCelularForTests();
    expect(modsCelular.ligado).toBe(true);
    vi.stubGlobal('localStorage', fakeStorage({ cp_mods_celular: '0' }));
    _reloadModsCelularForTests();
    expect(modsCelular.ligado).toBe(false);
  });

  it('ligar e desligar grava a chave e muda na hora, sem reload', () => {
    const storage = fakeStorage();
    vi.stubGlobal('localStorage', storage);
    _reloadModsCelularForTests();
    modsCelular.ligado = true;
    expect([modsCelular.ligado, storage.store.get('cp_mods_celular')]).toEqual([true, '1']);
    modsCelular.ligado = false;
    expect([modsCelular.ligado, storage.store.get('cp_mods_celular')]).toEqual([false, '0']);
  });

  it('storage bloqueado (modo privado): oculta e não quebra ao gravar', () => {
    const erro = () => { throw new Error('bloqueado'); };
    vi.stubGlobal('localStorage', { getItem: erro, setItem: erro, removeItem: erro });
    _reloadModsCelularForTests();
    expect(modsCelular.ligado).toBe(false);
    modsCelular.ligado = true;
    expect(modsCelular.ligado).toBe(true);
  });
});

describe('item do menu "⋯"', () => {
  it('sessão sem mod nenhum (faixa vazia ou só o nó engine, sem painel): sem item', () => {
    expect(itemModsCelular(false, null, 0)).toBeNull();
    expect(itemModsCelular(false, { type: 'Box', children: [] }, 0)).toBeNull();
    expect(itemModsCelular(false, { type: 'engine', ref: 1 } as never, 0)).toBeNull();
  });

  it('com faixa ou painel, no celular: item com a contagem de painéis; no desktop, nunca', () => {
    expect(itemModsCelular(false, { type: 'Box', children: ['CI'] }, 0)).toEqual({ paineis: 0 });
    expect(itemModsCelular(false, null, 3)).toEqual({ paineis: 3 });
    expect(itemModsCelular(true, { type: 'Box', children: ['CI'] }, 3)).toBeNull();
  });

  it('rótulo é o destino da troca, com a contagem quando oculto', () => {
    expect(rotuloModsCelular(true, 3)).toBe(m.mods_celular_ocultar());
    expect(rotuloModsCelular(false, 0)).toBe(m.mods_celular_mostrar());
    expect(rotuloModsCelular(false, 1)).toBe(m.mods_celular_mostrar_um());
    expect(rotuloModsCelular(false, 2)).toBe(m.mods_celular_mostrar_paineis({ n: '2' }));
    expect(m.mods_celular_mostrar_paineis({ n: '2' })).toContain('2');
  });
});
