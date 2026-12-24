import { useEffect } from 'react';
import { View } from 'react-native';
import Svg, { Circle, G, Line, Text as SvgText } from 'react-native-svg';
import Animated, { Easing, useAnimatedProps, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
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
  useEffect(() => { at.value = reduced ? value : withTiming(value, { duration: 550, easing: Easing.bezier(0.23, 1, 0.32, 1) }); }, [at, value, reduced]);
  const arc = useAnimatedProps(() => ({ strokeDashoffset: ARC * (1 - at.value / 100) }));
  return <View accessible accessibilityLabel={m.ctx_uso_contexto()} accessibilityValue={{ min: 0, max: 100, now: Math.round(value) }}>
    <Svg width={SIZE} height={SIZE} viewBox={`0 0 ${SIZE} ${SIZE}`}>
      <G transform={`rotate(${START} 60 60)`}>
        <Circle cx="60" cy="60" r={R} fill="none" stroke={theme.tokens.fillSubtle} strokeWidth={13} strokeLinecap="round" strokeDasharray={[ARC, FULL]} />
        {value > 0 ? <AnimatedCircle cx="60" cy="60" r={R} fill="none" stroke={contextColor(theme, value, compact, theme.tokens.status.success)} strokeWidth={13}
          strokeLinecap="round" strokeDasharray={[ARC, FULL]} animatedProps={arc} /> : null}
      </G>
      {compact != null ? <Line x1={103.5} y1={60} x2={116.5} y2={60} transform={`rotate(${START + compact * 2.7} 60 60)`}
        stroke={theme.tokens.text.primary} strokeWidth={3} strokeLinecap="round" /> : null}
      <SvgText x="60" y="69" fontSize="29" fontWeight="600" textAnchor="middle" fill={theme.tokens.text.primary}>{`${Math.round(value)}%`}</SvgText>
      <SvgText x="60" y="105" fontSize="12" textAnchor="middle" fill={theme.tokens.text.secondary}>{m.ctx_contexto().toLowerCase()}</SvgText>
    </Svg>
  </View>;
}
