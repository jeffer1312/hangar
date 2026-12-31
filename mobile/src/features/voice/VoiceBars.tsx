import { useContext, useEffect } from 'react';
import { View } from 'react-native';
import Animated, { cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming, type SharedValue } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { SPACE } from '../../theme/scale';

const MIN = 0.18;
const TAU = Math.PI * 2;
// Centro mais alto que as pontas: lê como onda.
const shape = (count: number, i: number) => 0.55 + 0.45 * Math.sin(((i + 0.5) / count) * Math.PI);

function Bar({ i, count, height, color, phase }: { i: number; count: number; height: number; color: string; phase: SharedValue<number> }) {
  const weight = shape(count, i);
  const style = useAnimatedStyle(() => ({ transform: [{ scaleY: MIN + 0.7 * weight * (0.5 + 0.5 * Math.sin(phase.value * 2 - i * 0.9)) }] }));
  return <Animated.View style={[styles.bar, { height, backgroundColor: color }, style]} />;
}

/** A onda do botão com a chamada ligada. Relógio na thread de UI; o JS só liga e desliga. */
export function VoiceBars({ color, count, height }: { color: string; count: number; height: number }) {
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const running = !reduced && !paused;
  const phase = useSharedValue(0);
  useEffect(() => {
    if (!running) return;
    phase.value = withRepeat(withTiming(phase.value + TAU, { duration: 1400, easing: Easing.linear }), -1, false);
    return () => cancelAnimation(phase);
  }, [running, phase]);
  return (
    <View testID="voice-bars" style={[styles.row, { height }]} pointerEvents="none"
      accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      {Array.from({ length: count }, (_, i) => <Bar key={i} i={i} count={count} height={height} color={color} phase={phase} />)}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  row: { flexDirection: 'row', alignItems: 'center', gap: SPACE[0.5] },
  bar: { width: 3, borderRadius: theme.base.radius.full },
}));
