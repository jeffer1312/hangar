import { describe, expect, it } from 'vitest';
import { applyListFrame, type ListSnapshot } from './sessionList';
import fixtures from './sessionList.fixtures.json';
import type { SessionInfo } from './types';

interface Case { name: string; before: SessionInfo[]; after: SessionInfo[]; frame: { base?: string; rows: SessionInfo[] } }
const cases = fixtures.cases as unknown as Case[];
const sess = (name: string, state: SessionInfo['state'] = 'idle'): SessionInfo => ({ name, state });

describe('quadro da lista ao vivo', () => {
  it.each(cases)('$name', ({ before, after, frame }) => {
    const current: ListSnapshot = { seq: 'r1', rows: before };
    const next = applyListFrame(JSON.stringify(frame), current);
    expect(next).toEqual({ seq: 'r2', rows: after });
    if (!frame.base) return;
    const sent = new Set(frame.rows.map((row) => row.name));
    for (const row of next!.rows) {
      if (!sent.has(row.name)) expect(row, row.name).toBe(current.rows.find((old) => old.name === row.name));
    }
  });

  it('servidor antigo manda só a lista, sem retrato para a diferença seguinte', () => {
    const next = applyListFrame(JSON.stringify([sess('a')]), { seq: 'r1', rows: [sess('b')] });
    expect(next).toEqual({ seq: null, rows: [sess('a')] });
    expect(applyListFrame(JSON.stringify({ base: 'r1', seq: 'r2', rows: [], removed: [] }), next)).toBeNull();
  });

  it('diferença sobre um retrato que o app não tem é recusada', () => {
    const delta = JSON.stringify({ base: 'r1', seq: 'r2', rows: [sess('a', 'working')], removed: [] });
    expect(applyListFrame(delta, null)).toBeNull();
    expect(applyListFrame(delta, { seq: 'r9', rows: [sess('a')] })).toBeNull();
  });

  it('ordem que não fecha com as linhas pede a lista inteira', () => {
    const current = { seq: 'r1', rows: [sess('a'), sess('b')] };
    for (const order of [['b'], ['b', 'z']]) {
      expect(applyListFrame(JSON.stringify({ base: 'r1', seq: 'r2', rows: [], removed: [], order }), current)).toBeNull();
    }
  });

  it('quadro torto lança', () => {
    for (const data of ['{torto', 'null', '{}', '{"seq":"r2"}', '{"base":null,"seq":"r2","rows":[],"removed":[]}', '{"base":"r1","seq":"r2","rows":[]}']) {
      expect(() => applyListFrame(data, { seq: 'r1', rows: [] }), data).toThrow();
    }
  });
});
