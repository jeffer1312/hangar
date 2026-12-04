import { describe, expect, it } from 'vitest';
import { movedOrder, orderRanks, renamedInOrder, seededOrder, sortByOrder } from './manualOrder';

const solo = (...keys: string[]) => keys.map((k) => [k]);

describe('manualOrder', () => {
  it('troca com a vizinha e para nas pontas', () => {
    const order = ['a', 'b', 'c'];
    const list = [solo('a', 'b', 'c')];
    expect(movedOrder(order, list, 'b', 1)).toEqual(['a', 'c', 'b']);
    expect(movedOrder(order, list, 'b', -1)).toEqual(['b', 'a', 'c']);
    expect(movedOrder(order, list, 'a', -1)).toBeNull();
    expect(movedOrder(order, list, 'c', 1)).toBeNull();
    expect(movedOrder(order, list, 'x', 1)).toBeNull();
  });

  it('grupo anda como um bloco, por qualquer membro', () => {
    const order = ['a', 'g1', 'g2', 'c'];
    const list = [[['a'], ['g1', 'g2'], ['c']]];
    expect(movedOrder(order, list, 'c', -1)).toEqual(['a', 'c', 'g1', 'g2']);
    expect(movedOrder(order, list, 'g2', -1)).toEqual(['g1', 'g2', 'a', 'c']);
  });

  it('outras seções ficam no lugar', () => {
    const order = ['x::1', 'h::a', 'x::2', 'h::b'];
    const list = [solo('x::1', 'x::2'), solo('h::a', 'h::b')];
    expect(movedOrder(order, list, 'h::a', 1)).toEqual(['x::1', 'h::b', 'x::2', 'h::a']);
  });

  it('sessão fora da ordem entra no fim; semente põe a tela primeiro', () => {
    expect(movedOrder(['a'], [solo('a', 'new')], 'new', -1)).toEqual(['new', 'a']);
    expect(seededOrder(['off', 'a'], ['b', 'a'])).toEqual(['b', 'a', 'off']);
  });

  it('ordena pela posição e manda as desconhecidas para o fim, por nome', () => {
    const row = (name: string) => ({ serverId: 'h', name });
    const rows = [row('z'), row('b'), row('a'), row('y')];
    expect(sortByOrder(rows, orderRanks(['h::b', 'h::y', 'h::b'])).map((r) => r.name)).toEqual(['b', 'y', 'a', 'z']);
  });

  it('renomear mantém o lugar', () => {
    expect(renamedInOrder(['a', 'b'], 'a', 'c')).toEqual(['c', 'b']);
    expect(renamedInOrder(['a'], 'x', 'c')).toBeNull();
    expect(renamedInOrder(['c', 'b', 'a'], 'a', 'c')).toEqual(['b', 'c']);
  });
});
