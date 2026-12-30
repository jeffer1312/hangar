import type { ReactNode } from 'react';
import { Pressable, Text, View, type LayoutChangeEvent } from 'react-native';
import Animated, { useAnimatedProps, useAnimatedStyle } from 'react-native-reanimated';
import Svg, { Circle } from 'react-native-svg';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { machineMoveSettled, machineMoveStepText, type MachineMoveStep } from '@hangar/core';
import { misturar } from '../../theme/paleta';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from '../config/colors';
import { Reveal, WHOLE, circle, mix, AnimatedPath, useTo } from '../mainMachine/Stage';
import { FILES_COLOR, MoveSphere } from './MoveStage';

export const CARD_HEIGHT = 118;
/** O meio do logo do cartão, de cima para baixo. */
export const CARD_ORB_Y = 34;

/** O cartão de uma sessão em "Quem vai"; sem `onPress`, só mostra. */
export function RiderCard({ provider, name, note, on, width, onPress, onLayout }: {
  provider: string; name: string; note: string; on: boolean; width: number; onPress?: () => void; onLayout?: (event: LayoutChangeEvent) => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const lit = useTo(on ? 1 : 0, 240);
  const face = useAnimatedStyle(() => ({ opacity: mix(0.5, 1, lit.value) }));
  const dashed = useAnimatedStyle(() => ({ opacity: 1 - lit.value }));
  return <Pressable accessibilityRole="checkbox" accessibilityLabel={`${name}, ${note}`} accessibilityState={{ checked: on, disabled: !onPress }} disabled={!onPress}
    onPress={onPress} onLayout={onLayout} style={({ pressed }) => [styles.card, { width, backgroundColor: theme.tokens.fillSubtle, transform: [{ scale: pressed ? 0.965 : 1 }] }]}>
    <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, styles.cardEdge, styles.dashed, { borderColor: c.borderStrong }, dashed]} />
    <Reveal on={on} from={1} duration={240} style={[StyleSheet.absoluteFill, styles.cardEdge, { borderColor: c.accent, backgroundColor: withAlpha(c.accent, 0.14) }]} />
    <Animated.View style={face}><MoveSphere provider={provider} size={40} /></Animated.View>
    <Text numberOfLines={1} maxFontSizeMultiplier={1.3} style={[styles.cardName, { color: on ? c.text : c.muted }]}>{name}</Text>
    <Text numberOfLines={1} maxFontSizeMultiplier={1.3} style={[styles.cardNote, { color: c.faint }]}>{note}</Text>
    <Reveal on={on} from={0.7} spring style={[styles.tick, { backgroundColor: c.accent }]}><Icon name="Check" size={12} color={theme.ink.onAccent} /></Reveal>
  </Pressable>;
}

/** Uma etiqueta de "Fora do git". */
export function FileChip({ icon, name, note, on, onPress, onLayout }: {
  icon: IconName; name: string; note: string; on: boolean; onPress?: () => void; onLayout?: (event: LayoutChangeEvent) => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const lit = useTo(on ? 1 : 0, 220);
  const off = useAnimatedStyle(() => ({ opacity: 1 - lit.value }));
  return <Pressable accessibilityRole="checkbox" accessibilityLabel={`${name}, ${note}`} accessibilityState={{ checked: on, disabled: !onPress }} disabled={!onPress}
    onPress={onPress} onLayout={onLayout} hitSlop={4} style={({ pressed }) => [styles.chip, { transform: [{ scale: pressed ? 0.965 : 1 }] }]}>
    <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, styles.chipEdge, styles.dashed, { borderColor: c.borderStrong }, off]} />
    <Reveal on={on} from={1} duration={220} style={[StyleSheet.absoluteFill, styles.chipEdge, { borderColor: withAlpha(FILES_COLOR, 0.8), backgroundColor: withAlpha(FILES_COLOR, 0.13) }]} />
    <View style={styles.chipIcon}>
      <Animated.View style={[StyleSheet.absoluteFill, off]}><Icon name={icon} size={16} color={c.faint} /></Animated.View>
      <Reveal on={on} from={0.8} duration={220} style={StyleSheet.absoluteFill}><Icon name="Check" size={16} color={theme.tokens.status.success} /></Reveal>
    </View>
    <Text numberOfLines={1} ellipsizeMode="middle" maxFontSizeMultiplier={1.3} style={[styles.chipName, { color: c.text }]}>{name}</Text>
    <Text numberOfLines={1} maxFontSizeMultiplier={1.3} style={[styles.chipNote, { color: c.muted }]}>{note}</Text>
  </Pressable>;
}

const RING = 10.5;
const RING_LENGTH = 2 * Math.PI * RING;

/** A linha de uma sessão na ida: a parte já enviada enche a linha e o anel. */
export function StepRow({ provider, name, step, machine }: { provider: string; name: string; step: MachineMoveStep; machine: string }) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const good = theme.tokens.status.success, bad = theme.tokens.status.warning;
  const done = step.kind === 'done';
  const trouble = step.kind === 'failed' || step.kind === 'silent';
  const settled = machineMoveSettled(step);
  const part = useTo(step.part, 700);
  const live = useTo(settled ? 0 : 1, 300, 0);
  const fill = useAnimatedStyle(() => ({ width: `${100 * part.value}%`, opacity: live.value }));
  const rest = useAnimatedStyle(() => ({ opacity: live.value }));
  const turn = useAnimatedProps(() => ({ strokeDashoffset: WHOLE - RING_LENGTH * part.value, strokeOpacity: part.value > 0.01 ? 1 : 0 }));
  const text = machineMoveStepText(step, machine);
  return <View accessible accessibilityLabel={`${name}, ${text}`} style={[styles.row, { backgroundColor: theme.tokens.fillSubtle, borderColor: c.border }]}>
    <Animated.View pointerEvents="none" style={[styles.fill, fill]}>
      <LinearGradient colors={[withAlpha(c.accent, 0.06), withAlpha(c.accent, 0.2)]} start={{ x: 0, y: 0 }} end={{ x: 1, y: 0 }} style={styles.flex} />
    </Animated.View>
    <Reveal on={done} from={1} duration={300} delay={350} style={[StyleSheet.absoluteFill, { backgroundColor: withAlpha(good, 0.09) }]} />
    <MoveSphere provider={provider} size={36} />
    <View style={styles.rowText}>
      <Text numberOfLines={1} style={[styles.rowName, { color: c.text }]}>{name}</Text>
      <Text numberOfLines={3} style={[styles.rowStep, { color: done ? good : trouble ? bad : c.muted }]}>{text}</Text>
    </View>
    <View style={styles.end}>
      {trouble ? <View style={[StyleSheet.absoluteFill, styles.center]}><Icon name="CircleAlert" size={22} color={bad} /></View> : <Animated.View style={[StyleSheet.absoluteFill, rest]}>
        <Svg width={26} height={26} viewBox="0 0 26 26" fill="none" strokeWidth={2.6} strokeLinecap="round">
          <Circle cx={13} cy={13} r={RING} stroke={c.borderStrong} />
          <AnimatedPath d={circle(13, 13, RING)} stroke={c.accent} strokeDasharray={[WHOLE, WHOLE]} animatedProps={turn} />
        </Svg>
      </Animated.View>}
      <Reveal on={done} from={0.7} spring delay={350} style={[StyleSheet.absoluteFill, styles.center, styles.arrived, { backgroundColor: good }]}>
        <Icon name="Check" size={15} color={theme.tokens.text.inverse} />
      </Reveal>
    </View>
  </View>;
}

/** O peso da ida: um trecho por sessão e o dos arquivos. */
export function WeightBar({ sessions, files, total }: { sessions: readonly number[]; files: number; total: number }) {
  const { theme } = useUnistyles();
  const accent = theme.tokens.accent.base;
  const share = (bytes: number) => (total ? bytes / total : 0);
  return <View style={[styles.bar, { backgroundColor: theme.tokens.fillSubtle }]} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
    {sessions.map((bytes, index) => <Slice key={index} share={share(bytes)} color={misturar(accent, '#ffffff', Math.min(0.6, 0.22 * index))} />)}
    <Slice share={share(files)} color={FILES_COLOR} />
  </View>;
}

function Slice({ share, color }: { share: number; color: string }) {
  const value = useTo(share, 500);
  const anim = useAnimatedStyle(() => ({ flexGrow: value.value, minWidth: value.value > 0 ? 7 : 0 }));
  return <Animated.View style={[styles.slice, { backgroundColor: color }, anim]} />;
}

export function Heading({ text, children }: { text: string; children?: ReactNode }) {
  const c = useSettingsColors();
  return <View style={styles.heading}><Text accessibilityRole="header" style={[styles.headingText, { color: c.text }]}>{text}</Text>{children}</View>;
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  center: { alignItems: 'center', justifyContent: 'center' },
  dashed: { borderStyle: 'dashed' },
  card: { minHeight: CARD_HEIGHT, paddingTop: CARD_ORB_Y - 20, paddingBottom: theme.base.space[2], paddingHorizontal: theme.base.space[1.5], alignItems: 'center', borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
  cardEdge: { borderWidth: 1.5, borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
  cardName: { marginTop: theme.base.space[2], maxWidth: '100%', fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold },
  cardNote: { maxWidth: '100%', fontSize: theme.base.text.xxs },
  tick: { position: 'absolute', right: 9, top: 9, width: 19, height: 19, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  chip: { minHeight: 36, maxWidth: '100%', flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], paddingLeft: theme.base.space[2], paddingRight: theme.base.space[3], borderRadius: theme.base.radius.md },
  chipEdge: { borderWidth: 1.5, borderRadius: theme.base.radius.md, borderCurve: 'continuous' },
  chipIcon: { width: 17, height: 17 },
  chipName: { flexShrink: 1, fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  chipNote: { fontSize: theme.base.text.xxs },
  row: { minHeight: 64, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[3], paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', overflow: 'hidden' },
  fill: { position: 'absolute', left: 0, top: 0, bottom: 0 },
  rowText: { flex: 1, minWidth: 0 },
  rowName: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  rowStep: { fontSize: theme.base.text.xs, lineHeight: 18 },
  end: { width: 26, height: 26 },
  arrived: { borderRadius: theme.base.radius.full },
  bar: { height: 8, flexDirection: 'row', gap: theme.base.space[0.5], borderRadius: theme.base.radius.sm, overflow: 'hidden' },
  slice: { flexBasis: 0, height: '100%', borderRadius: theme.base.radius.xs },
  heading: { minHeight: 28, marginTop: theme.base.space[4], marginBottom: theme.base.space[2], flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2] },
  headingText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
}));
