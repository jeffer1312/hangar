import { useContext, useEffect } from 'react';
import { cancelAnimation, Easing, useReducedMotion, useSharedValue, withRepeat, withTiming, type EasingFunction, type SharedValue } from 'react-native-reanimated';
import { WorkingMarkPaused } from './WorkingMark';

/** Valor que vai de `from` a `to` a cada `durationMs`, em laço, enquanto `active`. Para e volta a `from` com
 *  movimento reduzido ou fora da vista. `easing` vem de fora do componente: um novo a cada render reinicia o laço. */
export function useLoop(active: boolean, durationMs: number, { from = 0, to = 1, easing = Easing.linear }: {
  from?: number; to?: number; easing?: EasingFunction;
} = {}): { value: SharedValue<number>; running: boolean; reduced: boolean } {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const running = active && !reduced && !paused;
  const value = useSharedValue(from);
  useEffect(() => {
    if (!running) {
      cancelAnimation(value);
      value.value = from;
      return;
    }
    value.value = from;
    value.value = withRepeat(withTiming(to, { duration: durationMs, easing }), -1, false);
    return () => cancelAnimation(value);
  }, [running, from, to, durationMs, easing, value]);
  return { value, running, reduced };
}
