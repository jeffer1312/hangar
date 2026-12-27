import { useReducedMotion, useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';

// Toque com encolhida leve (0.96, salvo peça larga): o retorno visual de botão que não pinta fundo ao apertar.
// Com "Reduzir movimento" ligado, nada se mexe.
export function usePressScale(to = 0.96, inMs = 90, outMs = 160) {
  const reduced = useReducedMotion();
  const scale = useSharedValue(1);
  const style = useAnimatedStyle(() => ({ transform: [{ scale: scale.value }] }));
  return {
    style,
    onPressIn: () => { if (!reduced) scale.value = withTiming(to, { duration: inMs }); },
    onPressOut: () => { scale.value = withTiming(1, { duration: reduced ? 0 : outMs }); },
  };
}
