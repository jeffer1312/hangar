import { useEffect, useMemo, useRef, useState } from 'react';
import { Animated as NativeAnimated, Easing as NativeEasing, View } from 'react-native';
import Animated, {
  cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withSequence, withTiming,
} from 'react-native-reanimated';
import Svg, { Circle, Path } from 'react-native-svg';
import { HANGAR_MARK_ARCS } from '../../ui/HangarMark';
import { loopCurve, thereAndBack, useNativeLoop } from '../../ui/useNativeLoop';

/** O roxo do Assistente: halo, anel da rodada, pontos e check da abertura. */
export const ASSISTANT_GLOW = '#b38cff';

// Os arcos giram em volta do próprio centro (y = 11,5 no quadro de 24): o viewBox deslocado põe esse
// centro no meio da View, e o giro não balança.
const VIEWBOX = '0 -0.5 24 24';
const OUTER_TURN = 2400;
const INNER_TURN = 1800;
const BREATH = 3000;
const breathCurve = thereAndBack(NativeEasing.inOut(NativeEasing.sin));

/**
 * A marca do Hangar viva. Parada, o arco de fora respira com halo roxo; `running`, os arcos giram em
 * sentidos opostos com um anel de cor; `pulse` que sobe solta um pulso circular uma vez.
 * `breathe` falso: parada é a marca simples, e a troca é suave (o anel aparece, os arcos aceleram do
 * repouso e, na volta, assentam no ângulo de repouso enquanto o anel some).
 * `active` falso (tela coberta) congela; movimento reduzido deixa tudo parado.
 */
export function AssistantMark({ size, color, inner = ASSISTANT_GLOW, running = false, active = true, pulse = 0, halo = true, breathe = true }: {
  size: number; color: string; inner?: string; running?: boolean; active?: boolean; pulse?: number; halo?: boolean; breathe?: boolean;
}) {
  const reduced = useReducedMotion();
  const animate = active && !reduced;
  const breathing = breathe && !running;
  const breathLoop = useNativeLoop(animate && breathing, BREATH);
  // Quanto da respiração aparece: some rápido quando os arcos começam a girar e volta devagar, porque o ciclo retoma de onde parou.
  const [depth] = useState(() => new NativeAnimated.Value(0));
  useEffect(() => {
    const change = NativeAnimated.timing(depth, { toValue: breathing && !reduced ? 1 : 0, duration: breathing ? BREATH / 2 : 200, useNativeDriver: true, isInteraction: false });
    change.start();
    return () => change.stop();
  }, [breathing, reduced, depth]);
  const { arcBreath, haloBreath } = useMemo(() => {
    const breath = NativeAnimated.multiply(loopCurve(breathLoop, breathCurve), depth);
    const between = (from: number, to: number) => breath.interpolate({ inputRange: [0, 1], outputRange: [from, to] });
    return {
      arcBreath: { opacity: between(0.8, 1), transform: [{ scale: between(1, 1.06) }] },
      haloBreath: { opacity: between(0.14, 0.34), transform: [{ scale: between(0.92, 1.04) }] },
    };
  }, [breathLoop, depth]);
  const outer = useSharedValue(0);
  const innerTurn = useSharedValue(0);
  const ring = useSharedValue(1);
  const ringIn = useSharedValue(running ? 1 : 0);

  useEffect(() => {
    if (!animate) {
      outer.value = 0; innerTurn.value = 0; ringIn.value = running ? 1 : 0;
      return;
    }
    if (running) {
      outer.value = spin(outer.value, 360, OUTER_TURN, !breathe);
      innerTurn.value = spin(innerTurn.value, -360, INNER_TURN, !breathe);
      ringIn.value = breathe ? 1 : withTiming(1, { duration: SETTLE });
    } else if (breathe) {
      outer.value = withTiming(0, { duration: 300 });
      innerTurn.value = withTiming(0, { duration: 300 });
      ringIn.value = 0;
    } else {
      outer.value = settle(outer.value);
      innerTurn.value = settle(innerTurn.value);
      ringIn.value = withTiming(0, { duration: SETTLE });
    }
    return () => { cancelAnimation(outer); cancelAnimation(innerTurn); cancelAnimation(ringIn); };
  }, [animate, running, breathe, outer, innerTurn, ringIn]);

  const seenPulse = useRef(pulse);
  useEffect(() => {
    const grew = pulse > seenPulse.current;
    seenPulse.current = pulse;
    if (!grew || !animate) return;
    ring.value = 0;
    ring.value = withTiming(1, { duration: 900, easing: Easing.out(Easing.quad) });
  }, [pulse, animate, ring]);

  const outerStyle = useAnimatedStyle(() => ({ transform: [{ rotate: `${outer.value % 360}deg` }] }));
  const innerStyle = useAnimatedStyle(() => ({ transform: [{ rotate: `${innerTurn.value % 360}deg` }] }));
  const ringStyle = useAnimatedStyle(() => ({ opacity: ringIn.value, transform: [{ rotate: `${outer.value % 360}deg` }, { scale: 0.85 + 0.15 * ringIn.value }] }));
  const pulseStyle = useAnimatedStyle(() => ({ opacity: ring.value < 1 ? 0.8 * (1 - ring.value) : 0, transform: [{ scale: 1 + 1.2 * ring.value }] }));

  const haloSize = size * 1.5;
  const ringSize = size * 1.34;
  const centered = (d: number) => ({ position: 'absolute' as const, width: d, height: d, left: (size - d) / 2, top: (size - d) / 2 });
  const [outerArc, innerArc] = HANGAR_MARK_ARCS;
  return (
    <View style={{ width: size, height: size }} pointerEvents="none" accessible={false} importantForAccessibility="no-hide-descendants">
      {halo && breathing ? <NativeAnimated.View style={[centered(haloSize), { borderRadius: haloSize / 2, backgroundColor: ASSISTANT_GLOW }, haloBreath]} /> : null}
      {/* Sem respirar, o anel fica montado para sumir aos poucos na volta ao repouso. */}
      {running || !breathe ? <Animated.View style={[centered(ringSize), ringStyle]}>
        <Svg width={ringSize} height={ringSize} viewBox="0 0 24 24" fill="none">
          <Circle cx={12} cy={12} r={11} stroke={ASSISTANT_GLOW} strokeOpacity={0.25} strokeWidth={1.2} />
          <Circle cx={12} cy={12} r={11} stroke={ASSISTANT_GLOW} strokeWidth={1.6} strokeLinecap="round" strokeDasharray="22 47" />
        </Svg>
      </Animated.View> : null}
      <Animated.View style={[centered(size), { borderRadius: size / 2, borderWidth: 1.5, borderColor: ASSISTANT_GLOW }, pulseStyle]} />
      <NativeAnimated.View style={[centered(size), arcBreath]}>
        <Animated.View style={outerStyle}>
          <Svg width={size} height={size} viewBox={VIEWBOX} fill="none" stroke={color} strokeWidth={2.1} strokeLinecap="round"><Path d={outerArc.d} /></Svg>
        </Animated.View>
      </NativeAnimated.View>
      <Animated.View style={[centered(size), innerStyle]}>
        <Svg width={size} height={size} viewBox={VIEWBOX} fill="none" stroke={inner} strokeWidth={2.1} strokeLinecap="round"><Path d={innerArc.d} /></Svg>
      </Animated.View>
    </View>
  );
}

const SETTLE = 450;

/** Giro sem fim a partir de `from`; `ease` começa do repouso e chega na velocidade do giro em um quarto de volta. */
function spin(from: number, turn: number, ms: number, ease: boolean) {
  const loop = (start: number) => withRepeat(withTiming(start + turn, { duration: ms, easing: Easing.linear }), -1, false);
  if (!ease) return loop(from);
  // Partindo do zero, a velocidade final de um trecho com Easing.in(quad) é o dobro da média: metade do tempo do giro.
  return withSequence(withTiming(from + turn / 4, { duration: ms / 2, easing: Easing.in(Easing.quad) }), loop(from + turn / 4));
}

/** Volta ao ângulo de repouso mais perto, sem desenrolar as voltas já dadas. */
function settle(value: number) {
  const angle = value % 360;
  const target = Math.abs(angle) > 180 ? Math.sign(angle) * 360 : 0;
  return withSequence(withTiming(angle, { duration: 0 }), withTiming(target, { duration: SETTLE, easing: Easing.out(Easing.cubic) }));
}

/** Número que pulsa uma vez quando `value` sobe. */
export function usePopStyle(value: number, active: boolean) {
  const reduced = useReducedMotion();
  const scale = useSharedValue(1);
  const prev = useRef(value);
  useEffect(() => {
    const grew = value > prev.current;
    prev.current = value;
    if (!grew || reduced || !active) return;
    scale.value = withSequence(withTiming(1.3, { duration: 160 }), withTiming(1, { duration: 260 }));
  }, [value, reduced, active, scale]);
  return useAnimatedStyle(() => ({ transform: [{ scale: scale.value }] }));
}
