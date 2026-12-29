import { useEffect, useRef, useState } from 'react';
import { Animated, Easing } from 'react-native';

/** Progresso de um ciclo sem fim (cada volta soma 1), para opacidade e transform. Parado, segura o ponto; de volta, segue de perto dele.
 *  Fora do Reanimated porque lá cada quadro de um laço publica a árvore do app inteiro; o Animated escreve direto na view. */
export function useNativeLoop(running: boolean, durationMs: number): Animated.Value {
  const [progress] = useState(() => new Animated.Value(0));
  const stoppedAt = useRef<number | null>(null);
  useEffect(() => {
    if (!running) return;
    const from = stoppedAt.current ?? 0;
    if (stoppedAt.current !== null) progress.setValue(from);
    const loop = Animated.loop(Animated.timing(progress, { toValue: from + 1, duration: durationMs, easing: Easing.linear, useNativeDriver: true, isInteraction: false }));
    const startedAt = performance.now();
    loop.start();
    return () => {
      loop.stop();
      // Pelo relógio: no iOS, perguntar o valor ao lado nativo só responde no próximo redesenho, e a volta ficaria presa.
      stoppedAt.current = (from + (performance.now() - startedAt) / durationMs) % 1;
    };
  }, [running, durationMs, progress]);
  return progress;
}

const STEPS = 32;
const TURN = Array.from({ length: STEPS + 1 }, (_, i) => i / STEPS);
// Duas voltas: quem retoma no meio de uma termina no meio da seguinte. A emenda se repete para a curva que não volta ao começo cortar seco.
const POINTS = [...TURN, ...TURN.map((t) => t + 1)];

/** Curva de um ciclo sobre o progresso do `useNativeLoop`. */
export function loopCurve<T extends number | string>(progress: Animated.Value, curve: (t: number) => T): Animated.AnimatedInterpolation<T> {
  return progress.interpolate({ inputRange: POINTS, outputRange: [...TURN, ...TURN].map(curve) as number[] | string[] }) as Animated.AnimatedInterpolation<T>;
}

/** Vai de 0 a 1 e volta no mesmo ciclo, com `easing` em cada metade. */
export const thereAndBack = (easing: (t: number) => number) => (t: number) => easing(t < 0.5 ? t * 2 : 2 - t * 2);
