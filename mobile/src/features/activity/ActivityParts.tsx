import { useContext, useLayoutEffect, useRef, type ReactNode } from 'react';
import { Pressable, Text, View, type StyleProp, type TextStyle } from 'react-native';
import Animated, { Easing, useAnimatedStyle, useDerivedValue, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { formatDuration } from '@hangar/core';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';
import { ORB, type OrbActivity } from '../../ui/orbFrame';
import { usePressScale } from '../../ui/pressScale';
import { useLoop } from '../../ui/useLoop';
import { useNow } from '../../ui/useNow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { WorkingOrb } from '../../ui/WorkingOrb';

type Theme = ReturnType<typeof useUnistyles>['theme'];
export const EASE_OUT = Easing.bezier(0.23, 1, 0.32, 1);

export type Outcome = 'ok' | 'failed' | 'unsure';
export function outcomeColors(theme: Theme, outcome: Outcome): { fg: string; bg: string } {
  if (outcome === 'ok') return { fg: theme.tokens.status.success, bg: theme.tokens.pill.idle.bg };
  if (outcome === 'failed') return { fg: theme.tokens.status.error, bg: theme.tokens.pill.dead.bg };
  return { fg: theme.tokens.text.muted, bg: theme.tokens.fillSubtle };
}

/** Ponto que respira enquanto alguém roda. */
export function LiveDot() {
  const { theme } = useUnistyles();
  const { value } = useLoop(true, 2000);
  const pulse = useAnimatedStyle(() => {
    const low = Math.sin(Math.PI * value.value);
    return { opacity: 1 - 0.55 * low, transform: [{ scale: 1 - 0.18 * low }] };
  });
  return <Animated.View style={[styles.liveDot, { backgroundColor: theme.tokens.accent.base }, pulse]} />;
}

/** Botão que encolhe de leve ao toque. */
export function PressScale({ onPress, accessibilityLabel, selected, style, children }: {
  onPress: () => void; accessibilityLabel: string; selected?: boolean; style: StyleProp<object>; children: ReactNode;
}) {
  const press = usePressScale();
  return (
    <Pressable onPress={onPress} onPressIn={press.onPressIn} onPressOut={press.onPressOut} accessibilityRole="button" accessibilityLabel={accessibilityLabel}
      accessibilityState={selected === undefined ? undefined : { selected }}>
      <Animated.View style={[style, press.style]}>{children}</Animated.View>
    </Pressable>
  );
}

export function CountPill({ children }: { children: string | number }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.count, { color: theme.tokens.text.muted, backgroundColor: theme.tokens.fillSubtle }]}>{children}</Text>;
}

/** Seção da lista: nome, quantos e o que vem embaixo. `label` é o que o leitor de tela fala no lugar de nome e número. */
export function Section({ title, count, label, action, children }: {
  title: string; count?: string | number; label?: string; action?: ReactNode; children?: ReactNode;
}) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.section}>
      <View style={styles.sectionHead}>
        <View style={styles.sectionName} accessible accessibilityRole="header" accessibilityLabel={label ?? [title, count].filter((part) => part !== undefined).join(' · ')}>
          <Text style={[styles.sectionLabel, { color: theme.tokens.text.secondary }]}>{title}</Text>
          {count !== undefined ? <CountPill>{count}</CountPill> : null}
        </View>
        {action}
      </View>
      {children}
    </View>
  );
}

/** Superfície que junta linhas; `quiet` para o que já terminou. */
export function Card({ quiet = false, children }: { quiet?: boolean; children: ReactNode }) {
  const { theme } = useUnistyles();
  return <View style={[styles.card, { backgroundColor: superficie(theme, quiet ? 0.4 : 0.6), borderColor: theme.tokens.border.subtle }]}>{children}</View>;
}

export function OutcomeIcon({ outcome }: { outcome: Outcome }) {
  const { theme } = useUnistyles();
  const { fg, bg } = outcomeColors(theme, outcome);
  return (
    <View style={[styles.outcome, { backgroundColor: bg }]}>
      <Icon name={outcome === 'ok' ? 'Check' : outcome === 'failed' ? 'X' : 'Clock'} size={12} color={fg} />
    </View>
  );
}

// A mesma passada de luz da linha "trabalhando", sem a palavra ao lado.
const PASS_MS = 2600;
const MARGIN = 40;

export function LiveOrb({ activity }: { activity: OrbActivity }) {
  const { theme } = useUnistyles();
  const { value, running, reduced } = useLoop(true, PASS_MS);
  const light = useDerivedValue(() => -MARGIN + value.value * (ORB + 2 * MARGIN));
  return <WorkingOrb activity={activity} light={light} running={running} reduced={reduced} color={theme.tokens.accent.base} litColor={theme.tokens.text.primary} />;
}

/** Tempo correndo, em componente próprio: o segundo que passa redesenha só ele. */
export function Elapsed({ since, style, format }: { since: number; style?: StyleProp<TextStyle>; format?: (t: string) => string }) {
  const now = useNow(!useContext(WorkingMarkPaused)) / 1000;
  const shown = formatDuration(now - since);
  return <Text style={style}>{format ? format(shown) : shown}</Text>;
}

export interface LiveAction { before: string; target: string; after: string; activity: OrbActivity }
export const actionText = (action: LiveAction) => action.before + action.target + action.after;

/** O que ele faz agora. A troca de ação sobe de leve; a primeira só aparece. */
export function ActionText({ action, strong = false }: { action: LiveAction; strong?: boolean }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const text = actionText(action);
  const shown = useRef(text);
  const arrived = useSharedValue(1);
  useLayoutEffect(() => {
    if (shown.current === text) return;
    shown.current = text;
    if (reduced) return;
    arrived.value = 0;
    arrived.value = withTiming(1, { duration: 200, easing: EASE_OUT });
  }, [text, reduced, arrived]);
  const swap = useAnimatedStyle(() => ({ opacity: arrived.value, transform: [{ translateY: 5 * (1 - arrived.value) }] }));
  return (
    <Animated.View style={[styles.grow, swap]}>
      <Text style={[strong ? styles.actionStrong : styles.action, { color: strong ? theme.tokens.text.primary : theme.tokens.text.secondary }]} numberOfLines={strong ? 2 : 1}>
        {action.before}
        {action.target ? <Text style={[styles.target, { color: theme.tokens.text.primary }]}>{action.target}</Text> : null}
        {action.after}
      </Text>
    </Animated.View>
  );
}

const styles = StyleSheet.create((theme) => ({
  liveDot: { width: 6, height: 6, borderRadius: theme.base.radius.full },
  section: { gap: theme.base.space[2] },
  sectionHead: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', gap: theme.base.space[2], paddingHorizontal: theme.base.space[1] },
  sectionName: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], flexShrink: 1 },
  sectionLabel: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, flexShrink: 1 },
  count: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxxs, fontVariant: ['tabular-nums'], paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5], borderRadius: theme.base.radius.full, overflow: 'hidden' },
  card: { borderWidth: 1, borderRadius: theme.base.radius.md, borderCurve: 'continuous', overflow: 'hidden' },
  outcome: { width: 20, height: 20, borderRadius: theme.base.radius.full, alignItems: 'center', justifyContent: 'center' },
  grow: { flex: 1, minWidth: 0 },
  action: { ...theme.type.meta },
  actionStrong: { ...theme.type.label },
  target: { fontFamily: theme.base.fontMono, fontSize: theme.base.text.xxs },
}));
