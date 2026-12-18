import { describe, expect, it } from 'vitest';
import { subagentsAge, subagentsRunning } from './subagentsRunning';

describe('subagentsRunning', () => {
  it('sem subagente na lista nem na conversa não mostra nada', () => {
    expect(subagentsRunning({})).toBeNull();
    expect(subagentsRunning(null, { loaded: true, count: 0, since: null })).toBeNull();
  });
  it('só a lista: quantos e desde quando ela diz', () => {
    expect(subagentsRunning({ subagents_running: 2, subagents_since: 1_000 })).toEqual({ count: 2, since: 1_000 });
  });
  it('conversa carregada sabe de mais que a lista atrasada: vale a conversa', () => {
    expect(subagentsRunning({ subagents_running: 1, subagents_since: 1_500 }, { loaded: true, count: 3, since: 1_200 }))
      .toEqual({ count: 3, since: 1_200 });
  });
  it('conversa carregada sabe de menos que a lista atrasada: vale a conversa, também no começo', () => {
    expect(subagentsRunning({ subagents_running: 2, subagents_since: 900 }, { loaded: true, count: 1, since: 1_200 }))
      .toEqual({ count: 1, since: 1_200 });
    expect(subagentsRunning({ subagents_running: 2, subagents_since: 900 }, { loaded: true, count: 0, since: null })).toBeNull();
  });
  it('antes de a conversa carregar vale a lista', () => {
    expect(subagentsRunning({ subagents_running: 2, subagents_since: 900 }, { loaded: false, count: 0, since: null }))
      .toEqual({ count: 2, since: 900 });
  });
  it('sessão morta mostra zero em qualquer fonte', () => {
    expect(subagentsRunning({ state: 'dead', subagents_running: 2, subagents_since: 900 })).toBeNull();
    expect(subagentsRunning({ state: 'dead' }, { loaded: true, count: 3, since: 1_200 })).toBeNull();
  });
  it('começo desconhecido fica nulo, e o tempo some', () => {
    const shown = subagentsRunning({ subagents_running: 1 });
    expect(shown).toEqual({ count: 1, since: null });
    expect(subagentsAge(shown!.since, 2_000_000)).toBe('');
  });
});
