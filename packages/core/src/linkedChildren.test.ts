import { describe, expect, it } from 'vitest';
import { activeChildrenByParent, linkedChildren, linkedChildrenDone } from './linkedChildren';
import type { AggSession, SessionInfo } from './types';

const session = (serverId: string, name: string, extra: Partial<AggSession> = {}): AggSession => ({
  serverId, name, serverLabel: serverId, serverColor: '#123', state: 'idle', ...extra,
});

describe('linkedChildren', () => {
  const parent = session('srv-a', 'hangar');
  const doc = session('srv-a', 'hangar-doc', { linked_by: 'hangar', state: 'idle' });
  const review = session('srv-a', 'hangar-revisao', { linked_by: 'hangar', state: 'working' });
  const otherServer = session('srv-b', 'hangar-x', { linked_by: 'hangar' });
  const otherParent = session('srv-a', 'outra-filha', { linked_by: 'outro' });
  const unlinked = session('srv-a', 'solta', { linked_by: null });

  it('devolve só as filhas do mesmo servidor, ordenadas por nome', () => {
    const rows = [review, otherServer, parent, unlinked, doc, otherParent];
    expect(linkedChildren(rows, parent)).toEqual([doc, review]);
  });

  it('sem filhas devolve lista vazia', () => {
    expect(linkedChildren([parent, unlinked], parent)).toEqual([]);
  });

  it('lista de um servidor só, sem serverId, filtra só pelo pai', () => {
    const local = (name: string, linked_by?: string): SessionInfo => ({ name, state: 'idle', linked_by });
    const b = local('b', 'hangar');
    const a = local('a', 'hangar');
    expect(linkedChildren([b, local('hangar'), local('c', 'outro'), a], { name: 'hangar' })).toEqual([a, b]);
  });
});

describe('activeChildrenByParent', () => {
  const kid = (name: string, extra: Partial<AggSession>, serverId = 'srv-a') => session(serverId, name, { linked_by: 'pai', state: 'working', ...extra });

  it('conta só as ativas e diz o agente delas', () => {
    expect(activeChildrenByParent([
      kid('a', { provider: 'antigravity' }), kid('b', { provider: 'antigravity', state: 'awaiting_input' }),
      kid('c', { provider: 'codex', state: 'idle' }), kid('d', { linked_by: null }),
    ])).toEqual({ 'srv-a::pai': { count: 2, helper: 'antigravity' } });
  });

  it('filha do Claude e agentes diferentes juntos ficam no robô', () => {
    const helper = (...rows: AggSession[]) => activeChildrenByParent(rows)['srv-a::pai']?.helper;
    expect(helper(kid('a', { provider: 'claude' }))).toBe('bot');
    expect(helper(kid('a', { provider: 'claude', engine: 'gpt-6-luna' }))).toBe('codex');
    expect(helper(kid('a', { provider: 'codex' }), kid('b', { provider: 'opencode' }), kid('c', { provider: 'opencode' }))).toBe('bot');
  });

  it('a filha de outra máquina conta para o pai pelo nome da máquina na rede', () => {
    const remote = kid('a', { provider: 'codex', linked_by: 'notebook::pai' }, 'srv-b');
    expect(activeChildrenByParent([remote], new Map([['srv-a', 'notebook']]))).toEqual({ 'srv-a::pai': { count: 1, helper: 'codex' } });
    // A mesma máquina salva duas vezes: vale para as duas linhas do pai, e a filha listada em dobro conta uma vez.
    const twice = new Map([['srv-a', 'notebook'], ['srv-c', 'notebook'], ['srv-b', 'vm'], ['srv-d', 'vm']]);
    expect(activeChildrenByParent([remote, { ...remote, serverId: 'srv-d' }], twice)).toEqual({
      'srv-a::pai': { count: 1, helper: 'codex' }, 'srv-c::pai': { count: 1, helper: 'codex' },
    });
  });
});

describe('linkedChildrenDone', () => {
  it('conta só as concluídas (idle)', () => {
    const rows = [
      session('s', 'a', { state: 'working' }),
      session('s', 'b', { state: 'awaiting_input' }),
      session('s', 'c', { state: 'idle' }),
      session('s', 'd', { state: 'idle' }),
      session('s', 'e', { state: 'dead' }),
    ];
    expect(linkedChildrenDone(rows)).toBe(2);
  });

  it('lista vazia dá zero', () => {
    expect(linkedChildrenDone([])).toBe(0);
  });
});
