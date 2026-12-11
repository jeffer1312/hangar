import { describe, expect, it } from 'vitest';
import { movedMachine, orderMachineSections, orderMachines } from './machineOrder';
import { HIDDEN_SECTION_ID } from './sessionSections';

describe('machineOrder', () => {
  it('a ordem guardada vem primeiro e as máquinas fora dela ficam no fim, como vinham', () => {
    const id = (s: string) => s;
    expect(orderMachines(['a', 'b', 'c', 'd'], id, ['c', 'a'])).toEqual(['c', 'a', 'b', 'd']);
    expect(orderMachines(['a', 'b', 'c'], id, [])).toEqual(['a', 'b', 'c']);
    expect(orderMachines(['a', 'b', 'c'], id, ['off', 'c'])).toEqual(['c', 'a', 'b']);
  });

  it('troca com a vizinha e para nas pontas', () => {
    const shown = ['a', 'b', 'c'];
    expect(movedMachine([], shown, 'b', -1)).toEqual(['b', 'a', 'c']);
    expect(movedMachine([], shown, 'b', 1)).toEqual(['a', 'c', 'b']);
    expect(movedMachine([], shown, 'a', -1)).toBeNull();
    expect(movedMachine([], shown, 'c', 1)).toBeNull();
    expect(movedMachine([], shown, 'x', 1)).toBeNull();
  });

  it('a máquina fora da tela guarda o lugar e a nova entra no fim', () => {
    expect(movedMachine(['b', 'off', 'a'], ['b', 'a', 'new'], 'a', -1)).toEqual(['a', 'off', 'b', 'new']);
    expect(movedMachine(['b', 'off', 'a'], ['b', 'a', 'new'], 'new', -1)).toEqual(['b', 'off', 'new', 'a']);
  });

  it('só as seções das máquinas mudam de lugar; o topo e Ocultas ficam onde estão', () => {
    const sections = [{ id: 'state:awaiting_input' }, { id: 'state:working' }, { id: 'nb' }, { id: 'dp' }, { id: 'vm' }, { id: HIDDEN_SECTION_ID }];
    expect(orderMachineSections(sections, ['vm', 'nb']).map((s) => s.id))
      .toEqual(['state:awaiting_input', 'state:working', 'vm', 'nb', 'dp', HIDDEN_SECTION_ID]);
    expect(orderMachineSections(sections, []).map((s) => s.id)).toEqual(sections.map((s) => s.id));
  });
});
