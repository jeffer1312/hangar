import { useEffect, useRef, useState } from 'react';
import { Animated, Easing } from 'react-native';

/** Progresso de um ciclo sem fim (cada volta soma 1), para opacidade e transform. Parado, segura o ponto; de volta, segue de perto dele.
 *  Fora do Reanimated porque lá cada quadro de um laço publica a árvore do app inteiro; o Animated escreve direto na view. */
export function useNativeLoop(running: boolean, durationMs: number, { delayMs = 0, restart = false }: {
  /** Espera antes da primeira volta. */
  delayMs?: number;
  /** De volta à vista, recomeça do zero: para quem anda junto de um `useLoop`, que recomeça. */
  restart?: boolean;
} = {}): Animated.Value {
  const [progress] = useState(() => new Animated.Value(0));
  const stoppedAt = useRef<number | null>(null);
  useEffect(() => {
    if (!running) return;
    const from = stoppedAt.current ?? 0;
    if (restart || stoppedAt.current !== null) progress.setValue(from);
    const wait = stoppedAt.current === null ? delayMs : 0;
    const loop = Animated.loop(Animated.timing(progress, { toValue: from + 1, duration: durationMs, easing: Easing.linear, useNativeDriver: true, isInteraction: false }));
    const startedAt = performance.now() + wait;
    const timer = wait > 0 ? setTimeout(() => loop.start(), wait) : undefined;
    if (!timer) loop.start();
    return () => {
      clearTimeout(timer);
      loop.stop();
      const ran = performance.now() - startedAt;
      if (restart || ran < 0) return;
      // Pelo relógio: no iOS, perguntar o valor ao lado nativo só responde no próximo redesenho, e a volta ficaria presa.
      stoppedAt.current = (from + ran / durationMs) % 1;
    };
  }, [running, durationMs, delayMs, restart, progress]);
  return progress;
}

const turnOf = (steps: number) => Array.from({ length: steps + 1 }, (_, i) => i / steps);

/** Curva de um ciclo sobre o progresso do `useNativeLoop`. `steps`: em quantas retas ela vira; reta de verdade usa 1. */
export function loopCurve<T extends number | string>(progress: Animated.Value, curve: (t: number) => T, steps = 32): Animated.AnimatedInterpolation<T> {
  const turn = turnOf(steps);
  const values = turn.map(curve);
  // Duas voltas: quem retoma no meio de uma termina no meio da seguinte. A emenda se repete para a curva que não volta ao começo cortar seco.
  return progress.interpolate({ inputRange: [...turn, ...turn.map((t) => t + 1)], outputRange: [...values, ...values] as number[] | string[] }) as Animated.AnimatedInterpolation<T>;
}

/** Vai de 0 a 1 e volta no mesmo ciclo, com `easing` em cada metade. */
export const thereAndBack = (easing: (t: number) => number) => (t: number) => easing(t < 0.5 ? t * 2 : 2 - t * 2);
