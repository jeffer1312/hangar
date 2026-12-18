import { describe, expect, it } from 'vitest';
import { subagentsAge, subagentsRunning } from './subagentsRunning';

describe('subagentsRunning', () => {
  it('sem subagente na lista nem na conversa não mostra nada', () => {
    expect(subagentsRunning({})).toBeNull();
    expect(subagentsRunning(null, { count: 0, since: null })).toBeNull();
  });
  it('só a lista: quantos e desde quando ela diz', () => {
    expect(subagentsRunning({ subagents_running: 2, subagents_since: 1_000 })).toEqual({ count: 2, since: 1_000 });
  });
  it('a conversa aberta vale quando sabe de mais subagentes que a lista atrasada', () => {
    expect(subagentsRunning({ subagents_running: 1, subagents_since: 1_500 }, { count: 3, since: 1_200 })).toEqual({ count: 3, since: 1_200 });
  });
  it('o começo é o do mais antigo entre os dois lados', () => {
    expect(subagentsRunning({ subagents_running: 2, subagents_since: 900 }, { count: 1, since: 1_200 })).toEqual({ count: 2, since: 900 });
  });
  it('começo desconhecido fica nulo, e o tempo some', () => {
    const shown = subagentsRunning({ subagents_running: 1 });
    expect(shown).toEqual({ count: 1, since: null });
    expect(subagentsAge(shown!.since, 2_000_000)).toBe('');
  });
});
