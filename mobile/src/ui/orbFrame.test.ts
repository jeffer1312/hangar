// @vitest-environment node
import { expect, it } from 'vitest';
import fixtures from '../../../packages/core/src/workingOrb.fixtures.json';
import { ORB_TONES, orbFrame, orbPaths, type OrbActivity } from './orbFrame';

const circles = (paths: string[]) => paths.join('').match(/a[^a]+a/g)?.length ?? 0;

// Os quadros do mock aprovado, os mesmos que o app de PC confere.
it.each(fixtures.cases)('$activity em $sec s: os pontos do desenho aprovado', ({ activity, sec, light, dots }) => {
  const frame = orbFrame(activity as OrbActivity, sec, light);
  for (const { i, ...want } of dots) {
    for (const [field, value] of Object.entries(want)) {
      expect(frame[i][field as keyof typeof want], `ponto ${i}, ${field}`).toBeCloseTo(value, 4);
    }
  }
});

it('todo ponto entra em algum tom, também no meio da troca de atividade', () => {
  const total = orbFrame('think', 0, null).length;
  for (const paths of [orbPaths('think', 2.4, 0.5), orbPaths('edit', 2.4, 0.5, 'think', 0.5)]) {
    expect(paths).toHaveLength(ORB_TONES.length);
    expect(circles(paths)).toBe(total);
  }
});

it('a troca começa no desenho da atividade anterior', () => {
  expect(orbPaths('run', 3, null, 'search', 0)).toEqual(orbPaths('search', 3, null));
});
