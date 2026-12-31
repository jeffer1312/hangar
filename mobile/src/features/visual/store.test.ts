import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { parseVisualPair, type Server, type VisualListing } from '@hangar/core';

const core = vi.hoisted(() => ({ calls: 0, reply: [] as (() => Promise<unknown>)[] }));
vi.mock('@hangar/core', async (original) => ({
  ...await original<typeof import('@hangar/core')>(),
  getVisual: () => { const next = core.reply[Math.min(core.calls, core.reply.length - 1)]; core.calls++; return next(); },
}));
vi.mock('../../stores/servers', () => ({ useServers: Object.assign(() => null, { getState: () => ({ servers: [] }) }) }));

import { _resetVisualForTests, applyVisualPair, beginVisualRename, dismissVisualPairs, reloadVisual, renameVisualDismissed, useVisualStore, visualKey, watchVisual } from './store';

const server: Server = { id: 'srv', label: 'pc', baseUrl: 'http://pc:8765', token: 'tok' };
const pair = (id: string, changed = 0.1) => parseVisualPair({ id, url: 'http://x/a', source: 'auto', created_at: 1, width: 10, height: 10,
  before_bytes: 1, after_bytes: 1, changed, regions: [], masks: [] })!;
const listing = (...pairs: ReturnType<typeof pair>[]): VisualListing => ({ pairs });
const entry = () => useVisualStore.getState().entries[visualKey('srv', 'sess')];
// As leituras são promessas já resolvidas: algumas voltas de microtarefa bastam.
const settle = async () => { for (let turn = 0; turn < 20; turn++) await Promise.resolve(); };

let stops: (() => void)[] = [];
beforeEach(() => { _resetVisualForTests(); core.calls = 0; core.reply = []; stops = []; });
afterEach(() => { for (const stop of stops) stop(); });

describe('prints por sessão', () => {
  it('sem ninguém olhando, o SSE não gasta pedido', () => {
    core.reply = [async () => listing()];
    reloadVisual('srv', 'sess');
    expect(core.calls).toBe(0);
  });

  it('quem olha lê uma vez; a releitura guarda o mesmo objeto do par que não mudou', async () => {
    const a = pair('a');
    core.reply = [async () => listing(a, pair('b')), async () => listing(pair('a'), pair('b', 0.5))];
    stops.push(watchVisual(server, 'sess'));
    await settle();
    expect(core.calls).toBe(1);
    const first = entry()!.listing!.pairs;
    reloadVisual('srv', 'sess');
    await settle();
    const second = entry()!.listing!.pairs;
    expect(second[0]).toBe(first[0]);
    expect(second[1]).not.toBe(first[1]);
  });

  it('pedido com leitura em voo vira uma releitura só, depois dela', async () => {
    core.reply = [async () => listing(pair('a'))];
    stops.push(watchVisual(server, 'sess'));
    reloadVisual('srv', 'sess');
    reloadVisual('srv', 'sess');
    await settle();
    expect(core.calls).toBe(2);
  });

  it('servidor sem a rota não é falha; outra falha aparece', async () => {
    core.reply = [async () => { throw Object.assign(new Error('404: x'), { status: 404 }); }];
    stops.push(watchVisual(server, 'sess'));
    await settle();
    expect(entry()).toMatchObject({ listing: null, error: null, loading: false });
    core.reply = [async () => { throw new Error('caiu'); }];
    core.calls = 0;
    reloadVisual('srv', 'sess');
    await settle();
    expect(entry()?.error).toBe('caiu');
  });

  it('leitura que saiu antes de uma gravação não a desfaz, nem com o resultado nem com o erro, e lê de novo', async () => {
    let answer!: (value: VisualListing) => void;
    let fail!: (err: unknown) => void;
    core.reply = [async () => listing(pair('a'))];
    stops.push(watchVisual(server, 'sess'));
    await settle();
    core.reply = [() => new Promise((resolve) => { answer = resolve; }), async () => listing(pair('a', 0.5))];
    core.calls = 0;
    reloadVisual('srv', 'sess');
    applyVisualPair('srv', 'sess', pair('a', 0.5));
    answer(listing(pair('a'), pair('velho')));
    await settle();
    expect(entry()).toMatchObject({ error: null, loading: false });
    expect(entry()!.listing!.pairs).toMatchObject([{ id: 'a', changed: 0.5 }]);
    expect(core.calls).toBe(2);

    core.reply = [() => new Promise((_resolve, reject) => { fail = reject; }), async () => listing(pair('a', 0.9))];
    core.calls = 0;
    reloadVisual('srv', 'sess');
    applyVisualPair('srv', 'sess', pair('a', 0.9));
    fail(new Error('caiu'));
    await settle();
    expect(entry()).toMatchObject({ error: null, loading: false });
    expect(entry()!.listing!.pairs[0].changed).toBe(0.9);
    expect(core.calls).toBe(2);
  });

  it('o par regravado troca só ele', async () => {
    core.reply = [async () => listing(pair('a'), pair('b'))];
    stops.push(watchVisual(server, 'sess'));
    await settle();
    const before = entry()!.listing!.pairs;
    applyVisualPair('srv', 'sess', pair('b', 0.9));
    const after = entry()!.listing!.pairs;
    expect(after[0]).toBe(before[0]);
    expect(after[1].changed).toBe(0.9);
  });

  it('dispensar pares esconde só do cartão, sem tirar da lista, e limpa ids que saíram da sessão', async () => {
    core.reply = [async () => listing(pair('a'), pair('b')), async () => listing(pair('b'), pair('c'))];
    stops.push(watchVisual(server, 'sess'));
    await settle();
    dismissVisualPairs('srv', 'sess', ['a', 'b']);
    dismissVisualPairs('srv', 'sess', ['b']);
    expect(entry()?.dismissed).toEqual(['a', 'b']);
    expect(entry()?.listing?.pairs.map((p) => p.id)).toEqual(['a', 'b']);
    reloadVisual('srv', 'sess');
    await settle();
    expect(entry()?.dismissed).toEqual(['b']);
    expect(entry()?.listing?.pairs.map((p) => p.id)).toEqual(['b', 'c']);
  });

  it('renomear a sessão migra os IDs dispensados para o novo nome sem alterar leituras', () => {
    dismissVisualPairs('srv', 'old', ['a', 'b']);
    dismissVisualPairs('srv', 'new', ['b', 'c']);
    renameVisualDismissed('srv', 'old', 'new');
    expect(useVisualStore.getState().entries[visualKey('srv', 'old')]?.dismissed).toBeUndefined();
    expect(useVisualStore.getState().entries[visualKey('srv', 'new')]?.dismissed).toEqual(['b', 'c', 'a']);
  });

  it('protege dispensas contra releitura vazia durante renomeação em voo e migra no sucesso', async () => {
    core.reply = [async () => listing(pair('a'), pair('b')), async () => listing()];
    stops.push(watchVisual(server, 'old'));
    await settle();
    dismissVisualPairs('srv', 'old', ['a', 'b']);

    const finish = beginVisualRename('srv', 'old');
    reloadVisual('srv', 'old');
    await settle();
    // Pasta visual já movida no servidor devolve pairs: [], mas as dispensas permanecem até o rename concluir.
    expect(useVisualStore.getState().entries[visualKey('srv', 'old')]?.dismissed).toEqual(['a', 'b']);

    finish('new');
    finish(); // idempotente (ex.: finally após then)
    expect(useVisualStore.getState().entries[visualKey('srv', 'old')]?.dismissed).toBeUndefined();
    expect(useVisualStore.getState().entries[visualKey('srv', 'new')]?.dismissed).toEqual(['a', 'b']);
    expect(useVisualStore.getState().entries[visualKey('srv', 'new')]?.listing).toBeNull();
  });

  it('na falha da renomeação mantém as dispensas na origem e volta a podar em leituras seguintes', async () => {
    core.reply = [async () => listing(pair('a')), async () => listing(), async () => listing()];
    stops.push(watchVisual(server, 'old'));
    await settle();
    dismissVisualPairs('srv', 'old', ['a']);

    const finish = beginVisualRename('srv', 'old');
    reloadVisual('srv', 'old');
    await settle();
    expect(useVisualStore.getState().entries[visualKey('srv', 'old')]?.dismissed).toEqual(['a']);

    finish();
    expect(useVisualStore.getState().entries[visualKey('srv', 'old')]?.dismissed).toEqual(['a']);

    reloadVisual('srv', 'old');
    await settle();
    expect(useVisualStore.getState().entries[visualKey('srv', 'old')]?.dismissed).toBeUndefined();
  });
});
