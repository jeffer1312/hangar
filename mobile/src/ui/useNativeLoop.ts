import { useEffect, useState } from 'react';
import { Animated, Easing } from 'react-native';

/** Progresso de um ciclo sem fim (cada volta soma 1), para opacidade e transform. Parado, segura o ponto; de volta, segue dele.
 *  Fora do Reanimated porque lá cada quadro de um laço publica a árvore do app inteiro; o Animated escreve direto na view. */
export function useNativeLoop(running: boolean, durationMs: number): Animated.Value {
  const [progress] = useState(() => new Animated.Value(0));
  useEffect(() => {
    if (!running) return;
    let loop: Animated.CompositeAnimation | null = null;
    let stopped = false;
    // O valor corre no lado nativo: só ele sabe onde o ciclo parou.
    progress.stopAnimation((at) => {
      if (stopped) return;
      const from = at % 1;
      progress.setValue(from);
      loop = Animated.loop(Animated.timing(progress, { toValue: from + 1, duration: durationMs, easing: Easing.linear, useNativeDriver: true, isInteraction: false }));
      loop.start();
    });
    return () => { stopped = true; loop?.stop(); };
  }, [running, durationMs, progress]);
  return progress;
}

const STEPS = 32;
// Duas voltas: quem retoma no meio de uma termina no meio da seguinte.
const POINTS = Array.from({ length: STEPS * 2 + 1 }, (_, i) => i / STEPS);

/** Curva de um ciclo (`curve(0)` igual a `curve(1)`) sobre o progresso do `useNativeLoop`. */
export function loopCurve<T extends number | string>(progress: Animated.Value, curve: (t: number) => T): Animated.AnimatedInterpolation<T> {
  return progress.interpolate({ inputRange: POINTS, outputRange: POINTS.map((t) => curve(t % 1)) as number[] | string[] }) as Animated.AnimatedInterpolation<T>;
}

/** Vai de 0 a 1 e volta no mesmo ciclo, com `easing` em cada metade. */
export const thereAndBack = (easing: (t: number) => number) => (t: number) => easing(t < 0.5 ? t * 2 : 2 - t * 2);
