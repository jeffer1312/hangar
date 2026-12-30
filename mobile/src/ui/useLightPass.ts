import { useContext, useEffect, useState } from 'react';
import { Animated, Easing as NativeEasing } from 'react-native';
import { cancelAnimation, Easing, useReducedMotion, useSharedValue, withTiming, type SharedValue } from 'react-native-reanimated';
import { WorkingMarkPaused } from './WorkingMark';

/** Uma luz que atravessa peças dos dois lados, de 0 a 1 a cada `durationMs`: `value` no Reanimated, `native` no `Animated`.
 *  O JS solta as duas juntas a cada passada, porque dois laços sem fim perdem o compasso um do outro em minutos. */
export function useLightPass(durationMs: number): { value: SharedValue<number>; native: Animated.Value; running: boolean; reduced: boolean } {
  const reduced = useReducedMotion();
  const running = !useContext(WorkingMarkPaused) && !reduced;
  const value = useSharedValue(0);
  const [native] = useState(() => new Animated.Value(0));
  useEffect(() => {
    if (!running) return;
    let pass: Animated.CompositeAnimation | undefined;
    const go = () => {
      value.value = 0;
      value.value = withTiming(1, { duration: durationMs, easing: Easing.linear });
      native.setValue(0);
      pass = Animated.timing(native, { toValue: 1, duration: durationMs, easing: NativeEasing.linear, useNativeDriver: true, isInteraction: false });
      pass.start();
    };
    go();
    const timer = setInterval(go, durationMs);
    return () => {
      clearInterval(timer);
      pass?.stop();
      cancelAnimation(value);
      value.value = 0;
      native.setValue(0);
    };
  }, [running, durationMs, value, native]);
  return { value, native, running, reduced };
}
