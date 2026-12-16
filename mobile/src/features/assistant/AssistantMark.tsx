import { useEffect, useRef } from 'react';
import { View } from 'react-native';
import Animated, {
  cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withSequence, withTiming,
} from 'react-native-reanimated';
import Svg, { Circle, Path } from 'react-native-svg';
import { HANGAR_MARK_ARCS } from '../../ui/HangarMark';

/** O roxo do Assistente: halo, anel da rodada, pontos e check da abertura. */
export const ASSISTANT_GLOW = '#b38cff';

// Os arcos giram em volta do próprio centro (y = 11,5 no quadro de 24): o viewBox deslocado põe esse
// centro no meio da View, e o giro não balança.
const VIEWBOX = '0 -0.5 24 24';
const OUTER_TURN = 2400;
const INNER_TURN = 1800;
const BREATH = 1500;

/**
 * A marca do Hangar viva. Parada, o arco de fora respira com halo roxo; `running`, os arcos giram em
 * sentidos opostos com um anel de cor; `pulse` que sobe solta um pulso circular uma vez.
 * `active` falso (tela coberta) congela; movimento reduzido deixa tudo parado.
 */
export function AssistantMark({ size, color, inner = ASSISTANT_GLOW, running = false, active = true, pulse = 0, halo = true }: {
  size: number; color: string; inner?: string; running?: boolean; active?: boolean; pulse?: number; halo?: boolean;
}) {
  const reduced = useReducedMotion();
  const animate = active && !reduced;
  const breath = useSharedValue(0);
  const outer = useSharedValue(0);
  const innerTurn = useSharedValue(0);
  const ring = useSharedValue(1);

  useEffect(() => {
    if (!animate) {
      breath.value = 0; outer.value = 0; innerTurn.value = 0;
      return;
    }
    if (running) {
      breath.value = withTiming(0, { duration: 200 });
      outer.value = withRepeat(withTiming(outer.value + 360, { duration: OUTER_TURN, easing: Easing.linear }), -1, false);
      innerTurn.value = withRepeat(withTiming(innerTurn.value - 360, { duration: INNER_TURN, easing: Easing.linear }), -1, false);
    } else {
      outer.value = withTiming(0, { duration: 300 });
      innerTurn.value = withTiming(0, { duration: 300 });
      breath.value = withRepeat(withTiming(1, { duration: BREATH, easing: Easing.inOut(Easing.sin) }), -1, true);
    }
    return () => { cancelAnimation(breath); cancelAnimation(outer); cancelAnimation(innerTurn); };
  }, [animate, running, breath, outer, innerTurn]);

  const seenPulse = useRef(pulse);
  useEffect(() => {
    const grew = pulse > seenPulse.current;
    seenPulse.current = pulse;
    if (!grew || !animate) return;
    ring.value = 0;
    ring.value = withTiming(1, { duration: 900, easing: Easing.out(Easing.quad) });
  }, [pulse, animate, ring]);

  const outerStyle = useAnimatedStyle(() => ({
    opacity: 0.8 + 0.2 * breath.value,
    transform: [{ rotate: `${outer.value % 360}deg` }, { scale: 1 + 0.06 * breath.value }],
  }));
  const innerStyle = useAnimatedStyle(() => ({ transform: [{ rotate: `${innerTurn.value % 360}deg` }] }));
  const haloStyle = useAnimatedStyle(() => ({ opacity: 0.14 + 0.2 * breath.value, transform: [{ scale: 0.92 + 0.12 * breath.value }] }));
  const ringStyle = useAnimatedStyle(() => ({ transform: [{ rotate: `${outer.value % 360}deg` }] }));
  const pulseStyle = useAnimatedStyle(() => ({ opacity: ring.value < 1 ? 0.8 * (1 - ring.value) : 0, transform: [{ scale: 1 + 1.2 * ring.value }] }));

  const haloSize = size * 1.5;
  const ringSize = size * 1.34;
  const centered = (d: number) => ({ position: 'absolute' as const, width: d, height: d, left: (size - d) / 2, top: (size - d) / 2 });
  const [outerArc, innerArc] = HANGAR_MARK_ARCS;
  return (
    <View style={{ width: size, height: size }} pointerEvents="none" accessible={false} importantForAccessibility="no-hide-descendants">
      {halo && !running ? <Animated.View style={[centered(haloSize), { borderRadius: haloSize / 2, backgroundColor: ASSISTANT_GLOW }, haloStyle]} /> : null}
      {running ? <Animated.View style={[centered(ringSize), ringStyle]}>
        <Svg width={ringSize} height={ringSize} viewBox="0 0 24 24" fill="none">
          <Circle cx={12} cy={12} r={11} stroke={ASSISTANT_GLOW} strokeOpacity={0.25} strokeWidth={1.2} />
          <Circle cx={12} cy={12} r={11} stroke={ASSISTANT_GLOW} strokeWidth={1.6} strokeLinecap="round" strokeDasharray="22 47" />
        </Svg>
      </Animated.View> : null}
      <Animated.View style={[centered(size), { borderRadius: size / 2, borderWidth: 1.5, borderColor: ASSISTANT_GLOW }, pulseStyle]} />
      <Animated.View style={[centered(size), outerStyle]}>
        <Svg width={size} height={size} viewBox={VIEWBOX} fill="none" stroke={color} strokeWidth={2.1} strokeLinecap="round"><Path d={outerArc.d} /></Svg>
      </Animated.View>
      <Animated.View style={[centered(size), innerStyle]}>
        <Svg width={size} height={size} viewBox={VIEWBOX} fill="none" stroke={inner} strokeWidth={2.1} strokeLinecap="round"><Path d={innerArc.d} /></Svg>
      </Animated.View>
    </View>
  );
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
