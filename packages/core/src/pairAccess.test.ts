import { describe, expect, it } from 'vitest';
import { newReceivedInviteIds, pairAccessNotices, type PairAccessRow } from './pairAccess';

describe('newReceivedInviteIds', () => {
  it('primeira leitura não avisa nada', () => {
    expect(newReceivedInviteIds(null, ['a', 'b'])).toEqual([]);
  });
  it('só os ids que não estavam na leitura anterior', () => {
    expect(newReceivedInviteIds(['a'], ['a', 'b', 'c'])).toEqual(['b', 'c']);
  });
  it('convite que saiu não avisa', () => {
    expect(newReceivedInviteIds(['a', 'b'], ['b'])).toEqual([]);
  });
});

const own = (requested: boolean | undefined): PairAccessRow => ({
  serverId: 'pc', name: 'api', pair_externals: [{ alias: 'casa', owner: 'Ana', session: 'h', address: 'https://casa', level: 'view', pending: false, requested }],
});
const outside = (guest_kind: 'pair' | 'share', access_request: 'pending' | 'declined' | null = null): PairAccessRow => ({
  serverId: 'entrada', name: 'h', guest_kind, access_request,
  outside: { alias: 'casa', owner: 'Bia', localServerId: 'pc', localSession: 'api' },
});

describe('pairAccessNotices', () => {
  it('primeira leitura não avisa, mesmo com pedido aberto', () => {
    expect(pairAccessNotices(null, [own(true), outside('share')]).notices).toEqual([]);
  });
  it('pedido do par que passa de false a true avisa o dono uma vez', () => {
    const a = pairAccessNotices(null, [own(false)]);
    const b = pairAccessNotices(a.snapshot, [own(true)]);
    expect(b.notices).toEqual([{ kind: 'requested', serverId: 'pc', name: 'api', owner: 'Ana', alias: 'casa' }]);
    expect(pairAccessNotices(b.snapshot, [own(true)]).notices).toEqual([]);
  });
  it('par que aparece já com pedido não avisa', () => {
    const a = pairAccessNotices(null, []);
    expect(pairAccessNotices(a.snapshot, [own(true)]).notices).toEqual([]);
  });
  it('sem o campo é o mesmo que false', () => {
    const a = pairAccessNotices(null, [own(undefined)]);
    expect(pairAccessNotices(a.snapshot, [own(true)]).notices).toHaveLength(1);
  });
  it('mesmo alias com sessões diferentes: cada par tem o próprio pedido', () => {
    const row = (requested: [boolean, boolean]): PairAccessRow => ({
      serverId: 'pc', name: 'api', pair_externals: [
        { alias: 'casa', owner: 'Ana', session: 'h1', address: 'https://casa', level: 'view', pending: false, requested: requested[0] },
        { alias: 'casa', owner: 'Ana', session: 'h2', address: 'https://casa', level: 'view', pending: false, requested: requested[1] },
      ],
    });
    const a = pairAccessNotices(null, [row([true, false])]);
    expect([...a.snapshot.requested]).toEqual([['pc::api::casa::h1', true], ['pc::api::casa::h2', false]]);
    expect(pairAccessNotices(a.snapshot, [row([true, true])]).notices).toEqual([{ kind: 'requested', serverId: 'pc', name: 'api', owner: 'Ana', alias: 'casa' }]);
  });
  it('linha de fora: pair→share liberou, share→pair baixou', () => {
    const a = pairAccessNotices(null, [outside('pair', 'pending')]);
    const b = pairAccessNotices(a.snapshot, [outside('share')]);
    expect(b.notices).toEqual([{ kind: 'granted', serverId: 'entrada', name: 'h', owner: 'Bia' }]);
    expect(pairAccessNotices(b.snapshot, [outside('pair')]).notices).toEqual([{ kind: 'lowered', serverId: 'entrada', name: 'h', owner: 'Bia' }]);
  });
  it('pedido pendente que vira recusado avisa a recusa', () => {
    const a = pairAccessNotices(null, [outside('pair', 'pending')]);
    expect(pairAccessNotices(a.snapshot, [outside('pair', 'declined')]).notices).toEqual([{ kind: 'declined', serverId: 'entrada', name: 'h', owner: 'Bia' }]);
  });
  it('pedido cancelado (pending→null) não avisa', () => {
    const a = pairAccessNotices(null, [outside('pair', 'pending')]);
    expect(pairAccessNotices(a.snapshot, [outside('pair', null)]).notices).toEqual([]);
  });
  it('par da empresa: o aviso nomeia a pessoa, não a máquina', () => {
    const person = { account: 'bia', display_name: 'Bia Lima', org_slug: 'acme' };
    const mine = (requested: boolean): PairAccessRow => ({ ...own(requested), pair_externals: own(requested).pair_externals!.map((p) => ({ ...p, person })) });
    expect(pairAccessNotices(pairAccessNotices(null, [mine(false)]).snapshot, [mine(true)]).notices[0]).toMatchObject({ kind: 'requested', owner: 'Bia Lima' });
    const theirs = (kind: 'pair' | 'share'): PairAccessRow => ({ ...outside(kind), outside: { ...outside(kind).outside!, person } });
    expect(pairAccessNotices(pairAccessNotices(null, [theirs('pair')]).snapshot, [theirs('share')]).notices[0]).toMatchObject({ kind: 'granted', owner: 'Bia Lima' });
  });
  it('linha de fora nova não avisa', () => {
    const a = pairAccessNotices(null, []);
    expect(pairAccessNotices(a.snapshot, [outside('share')]).notices).toEqual([]);
  });
});
