import { createContext, useContext, useEffect, useMemo } from 'react';
import { Animated as NativeAnimated, View } from 'react-native';
import Animated, { cancelAnimation, Easing, useAnimatedProps, useReducedMotion, useSharedValue, withTiming, type SharedValue } from 'react-native-reanimated';
import Svg, { Path } from 'react-native-svg';
import { useOnScreen } from './onScreen';
import { loopCurve, useNativeLoop } from './useNativeLoop';

// A marca "trabalhando" do app de PC (WorkingMark em desktop-native/src/app/chrome.rs), no quadro
// de 24: raio, abertura, atraso de entrada e atraso do giro de cada arco. Mesmos números de lá.
const ARCS = [[9.1, 30, 0, 0], [6.35, 18, 0.09, 0.48], [3.6, 6, 0.18, 0.96]] as const;
const STROKE = 1.55;
const DRAW = 0.72;
const LOOP = 0.9;
const CYCLE = 3.2;
const ease = Easing.bezierFn(0.23, 1, 0.32, 1);

// Marca fora da vista (tela por baixo da pilha, gaveta fechada) para no quadro em que está.
export const WorkingMarkPaused = createContext(false);

const AnimatedPath = Animated.createAnimatedComponent(Path);

// O giro tem trechos curtos e rápidos. Em centésimos, o começo de cada um (0,15, 0,30, 0,63, 0,78, 0,9) cai num ponto da curva.
const TURN_STEPS = 100;

function span(c: number, from: number, to: number) {
  return ease(Math.min(1, Math.max(0, (c - from) / (to - from))));
}

// Só a entrada altera o traço; o giro usa Views para não redesenhar a geometria do SVG. O giro fica fora do Reanimated: a
// marca que sai da tela no meio dele travava o Android por segundos (reanimated#10434).
function arcPath(k: number, t: number) {
  'worklet';
  const [radius, gap, enter] = ARCS[k];
  const drawn = t < enter ? 0 : ease(Math.min(1, (t - enter) / DRAW));
  if (drawn <= 0) return { d: 'M12 12', strokeOpacity: 0, strokeWidth: STROKE };
  const r = radius;
  const start = ((180 - gap) * Math.PI) / 180;
  const sweepDeg = (180 + 2 * gap) * drawn;
  const end = start + (sweepDeg * Math.PI) / 180;
  const x0 = 12 + r * Math.cos(start);
  const y0 = 12 + r * Math.sin(start);
  const x1 = 12 + r * Math.cos(end);
  const y1 = 12 + r * Math.sin(end);
  return {
    d: `M${x0} ${y0}A${r} ${r} 0 ${sweepDeg > 180 ? 1 : 0} 1 ${x1} ${y1}`,
    strokeOpacity: 1,
    strokeWidth: STROKE,
  };
}

/** Giro (em graus) do arco `k` no ponto `whole` do ciclo. Só cresce: voltar de 360 a 0 no meio viraria o arco para trás. */
export function arcTurn(k: number, whole: number): number {
  const from = ARCS[k][3] / CYCLE;
  return 360 * span(whole, from, from + 0.33) + 360 * (k + 1) * span(whole, 0.63, 1);
}

function arcScale(whole: number): number {
  if (whole < 0.63) return 1;
  if (whole < 0.78) return 1 - 0.56 * span(whole, 0.63, 0.78);
  if (whole < 0.9) return 0.44 + 0.62 * span(whole, 0.78, 0.9);
  return 1.06 - 0.06 * span(whole, 0.9, 1);
}

function Arc({ k, entry, phase, size, color }: {
  k: number; entry: SharedValue<number>; phase: NativeAnimated.Value; size: number; color: string;
}) {
  const props = useAnimatedProps(() => arcPath(k, entry.value));
  const style = useMemo(() => ({ transform: [
    { rotate: loopCurve(phase, (t) => `${arcTurn(k, t)}deg`, TURN_STEPS) },
    { scale: loopCurve(phase, arcScale, TURN_STEPS) },
  ] }), [k, phase]);
  return (
    <NativeAnimated.View style={[{ position: 'absolute', width: size, height: size }, style]}>
      <Svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke={color} strokeLinecap="round">
        <AnimatedPath animatedProps={props} />
      </Svg>
    </NativeAnimated.View>
  );
}

// Os relógios ficam na UI; o JS só inicia e cancela ao mudar a visibilidade.
export function WorkingMark({ size = 16, color }: { size?: number; color: string }) {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const { ref: screenRef, onLayout: onScreenLayout, visible } = useOnScreen(!reduced && !paused);
  const running = !reduced && !paused && visible;
  const entry = useSharedValue(reduced ? LOOP : 0);
  const phase = useNativeLoop(running, CYCLE * 1000, { delayMs: LOOP * 1000 });
  useEffect(() => {
    if (reduced) entry.value = LOOP;
    if (!running) return;
    entry.value = withTiming(LOOP, { duration: Math.max(0, LOOP - entry.value) * 1000, easing: Easing.linear });
    return () => cancelAnimation(entry);
  }, [running, reduced, entry]);
  return (
    <View ref={screenRef} onLayout={onScreenLayout} collapsable={false} style={{ width: size, height: size }} pointerEvents="none">
      {ARCS.map((_, k) => <Arc key={k} k={k} entry={entry} phase={phase} size={size} color={color} />)}
    </View>
  );
}
