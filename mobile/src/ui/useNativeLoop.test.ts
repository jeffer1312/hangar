import { Animated } from 'react-native';
import { expect, it } from 'vitest';
import { loopCurve } from './useNativeLoop';

it('curva que não volta ao começo corta seco na emenda, sem quadro no meio do caminho', () => {
  const at = (progress: number) => Number(loopCurve(new Animated.Value(progress), (t) => t));
  expect(at(0.99)).toBeGreaterThan(0.9);
  expect(at(1.001)).toBeLessThan(0.1);
  expect(at(1.99)).toBeGreaterThan(0.9);
});
