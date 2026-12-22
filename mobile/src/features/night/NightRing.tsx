import { useEffect } from 'react';
import { Text, View } from 'react-native';
import Animated, { Easing, useAnimatedProps, useReducedMotion, useSharedValue, withTiming, type SharedValue } from 'react-native-reanimated';
import Svg, { Circle, Path } from 'react-native-svg';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { turnArc } from './dial';
import { ringArcs, type RingArc } from './model';

const AnimatedPath = Animated.createAnimatedComponent(Path);
const SIZE = 112;
const BOX = 120;
const RADIUS = 48;

export function useNightTones(): [waiting: string, choices: string, finished: string] {
  const { theme } = useUnistyles();
  return [theme.tokens.status.warning, theme.tokens.accent.base, theme.tokens.status.success];
}

/** O resumo da noite: um arco por assunto, no tamanho da contagem, e no meio quantos esperam. */
export function NightRing({ counts }: { counts: [waiting: number, choices: number, finished: number] }) {
  const { theme } = useUnistyles();
  const tones = useNightTones();
  const reduced = useReducedMotion();
  const drawn = useSharedValue(reduced ? 1 : 0);
  useEffect(() => { drawn.value = withTiming(1, { duration: reduced ? 0 : 800, easing: Easing.out(Easing.cubic) }); }, [drawn, reduced]);
  return (
    <View style={styles.box} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
      <Svg width={SIZE} height={SIZE} viewBox={`0 0 ${BOX} ${BOX}`}>
        <Circle cx={BOX / 2} cy={BOX / 2} r={RADIUS} fill="none" stroke={theme.tokens.fillSubtle} strokeWidth={13} />
        {ringArcs(counts).map((arc) => <RingPath key={arc.index} arc={arc} color={tones[arc.index]} drawn={drawn} />)}
      </Svg>
      <View style={styles.center}><Text style={styles.count} maxFontSizeMultiplier={1.2}>{counts[0]}</Text></View>
    </View>
  );
}

function RingPath({ arc, color, drawn }: { arc: RingArc; color: string; drawn: SharedValue<number> }) {
  const props = useAnimatedProps(() => ({ d: turnArc(arc.from, arc.sweep * drawn.value, BOX / 2, RADIUS) }));
  return <AnimatedPath animatedProps={props} fill="none" stroke={color} strokeWidth={13} strokeLinecap="round" />;
}

const styles = StyleSheet.create((theme) => ({
  box: { width: SIZE, height: SIZE },
  center: { ...StyleSheet.absoluteFillObject, alignItems: 'center', justifyContent: 'center' },
  count: { fontSize: theme.base.text.xxl, fontWeight: theme.base.weight.bold, color: theme.tokens.text.primary, fontVariant: ['tabular-nums'] },
}));
