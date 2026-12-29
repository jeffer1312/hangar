import { expect, it } from 'vitest';
import fixtures from './liveDelta.fixtures.json';
import { applyLiveDelta } from './liveDelta';

it.each(fixtures)('a diferença do servidor refaz o dado: $name', ({ base, next, delta }) => {
  expect(applyLiveDelta(base, JSON.stringify(delta))).toBe(next);
});

it('sem o dado de que a diferença parte, lança em vez de montar texto errado', () => {
  const delta = JSON.stringify({ base: 3, ops: [[3, 0, 'd']] });
  expect(applyLiveDelta('abc', delta)).toBe('abcd');
  expect(() => applyLiveDelta(undefined, delta)).toThrow('live_delta_without_base');
  expect(() => applyLiveDelta('ab', delta)).toThrow('live_delta_without_base');
});
