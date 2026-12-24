import { useEffect } from 'react';
import { View } from 'react-native';
import Svg, { Circle, G, Text as SvgText } from 'react-native-svg';
import Animated, { useAnimatedProps, useAnimatedStyle, useReducedMotion, useSharedValue, withSpring, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { EASE_OUT } from '../ui/motion';
import { contextColor } from './ContextBar';

const SIZE = 120;
const R = 50;
const FULL = 2 * Math.PI * R;
// Três quartos de volta, com a abertura embaixo.
const ARC = FULL * 0.75;
const START = 135;
const AnimatedCircle = Animated.createAnimatedComponent(Circle);

/** O contexto da conversa em um arco. `compact` (%): risco onde o Claude compacta sozinho. */
export function ContextGauge({ pct, compact }: { pct: number; compact: number | null }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const value = Math.min(100, Math.max(0, pct));
  const at = useSharedValue(reduced ? value : 0);
  useEffect(() => { at.value = reduced ? value : withTiming(value, { duration: 550, easing: EASE_OUT }); }, [at, value, reduced]);
  const arc = useAnimatedProps(() => ({ strokeDashoffset: ARC * (1 - at.value / 100) }));
  const shown = useSharedValue(compact == null ? 0 : 1);
  const angle = useSharedValue(compact ?? 100);
  useEffect(() => {
    shown.value = withTiming(compact == null ? 0 : 1, { duration: 180 });
    if (compact != null) angle.value = reduced ? compact : withSpring(compact, { duration: 340, dampingRatio: 0.75 });
  }, [angle, compact, reduced, shown]);
  const mark = useAnimatedStyle(() => ({ opacity: shown.value, transform: [{ rotate: `${START + angle.value * 2.7}deg` }] }));
  return <View accessible accessibilityLabel={m.ctx_uso_contexto()} accessibilityValue={{ min: 0, max: 100, now: Math.round(value) }}>
    <Svg width={SIZE} height={SIZE} viewBox={`0 0 ${SIZE} ${SIZE}`}>
      <G transform={`rotate(${START} 60 60)`}>
        <Circle cx="60" cy="60" r={R} fill="none" stroke={theme.tokens.fillSubtle} strokeWidth={13} strokeLinecap="round" strokeDasharray={[ARC, FULL]} />
        {value > 0 ? <AnimatedCircle cx="60" cy="60" r={R} fill="none" stroke={contextColor(theme, value, compact, theme.tokens.status.success)} strokeWidth={13}
          strokeLinecap="round" strokeDasharray={[ARC, FULL]} animatedProps={arc} /> : null}
      </G>
      <SvgText x="60" y="69" fontSize="29" fontWeight="600" textAnchor="middle" fill={theme.tokens.text.primary}>{`${Math.round(value)}%`}</SvgText>
      <SvgText x="60" y="105" fontSize="12" textAnchor="middle" fill={theme.tokens.text.secondary}>{m.ctx_contexto().toLowerCase()}</SvgText>
    </Svg>
    <Animated.View pointerEvents="none" style={[styles.turn, mark]}><View style={styles.mark} /></Animated.View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  turn: { position: 'absolute', left: 0, top: 0, width: SIZE, height: SIZE },
  mark: { position: 'absolute', left: 102, top: 58.5, width: 16, height: 3, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.text.primary },
}));
