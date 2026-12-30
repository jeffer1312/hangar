import { useContext, useLayoutEffect, useMemo, useRef, type ReactNode } from 'react';
import { ActivityIndicator, Animated as NativeAnimated, Text, View, type StyleProp, type TextStyle } from 'react-native';
import Animated, { useAnimatedStyle, useDerivedValue, useReducedMotion, useSharedValue, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { formatDuration } from '@hangar/core';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';
import { ORB, ORB_PASS_MS, type OrbActivity } from '../../ui/orbFrame';
import { useLoop } from '../../ui/useLoop';
import { loopCurve, useNativeLoop } from '../../ui/useNativeLoop';
import { useNow } from '../../ui/useNow';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { WorkingOrb } from '../../ui/WorkingOrb';
import { EASE_OUT } from '../assistant/AssistantPageParts';
import type { Outcome } from './agentModel';

type Theme = ReturnType<typeof useUnistyles>['theme'];

export function outcomeColors(theme: Theme, outcome: Outcome): { fg: string; bg: string } {
  if (outcome === 'ok') return { fg: theme.tokens.status.success, bg: theme.tokens.pill.idle.bg };
  if (outcome === 'failed') return { fg: theme.tokens.status.error, bg: theme.tokens.pill.dead.bg };
  return { fg: theme.tokens.text.muted, bg: theme.tokens.fillSubtle };
}

const breath = (t: number) => Math.sin(Math.PI * t);

/** Ponto que respira enquanto alguém roda. */
export function LiveDot() {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const loop = useNativeLoop(!useContext(WorkingMarkPaused) && !reduced, 2000);
  const pulse = useMemo(() => ({
    opacity: loopCurve(loop, (t) => 1 - 0.55 * breath(t)), transform: [{ scale: loopCurve(loop, (t) => 1 - 0.18 * breath(t)) }],
  }), [loop]);
  return <NativeAnimated.View style={[styles.liveDot, { backgroundColor: theme.tokens.accent.base }, pulse]} />;
}

export function CountPill({ children }: { children: string | number }) {
  const { theme } = useUnistyles();
  return <Text style={[styles.count, { color: theme.tokens.text.muted, backgroundColor: theme.tokens.fillSubtle }]}>{children}</Text>;
}

/** Seção da lista: nome, quantos e o que vem embaixo. */
export function Section({ title, count, action, children }: {
  title: string; count?: string | number; action?: ReactNode; children?: ReactNode;
}) {
  const { theme } = useUnistyles();
  return (
    <View style={styles.section}>
      <View style={styles.sectionHead}>
        <View style={styles.sectionName} accessible accessibilityRole="header" accessibilityLabel={[title, count].filter((part) => part !== undefined).join(' · ')}>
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

// Quanto a luz anda fora da bolinha, antes e depois.
const MARGIN = 40;

export function LiveOrb({ activity }: { activity: OrbActivity }) {
  const { theme } = useUnistyles();
  const { value, running, reduced } = useLoop(true, ORB_PASS_MS);
  const light = useDerivedValue(() => -MARGIN + value.value * (ORB + 2 * MARGIN));
  return <WorkingOrb activity={activity} light={light} running={running} reduced={reduced} color={theme.tokens.accent.base} litColor={theme.tokens.text.primary} />;
}

/** Roda enquanto o comando vive; atrás do detalhe, para. */
export function LiveSpinner() {
  const { theme } = useUnistyles();
  return <ActivityIndicator size="small" color={theme.tokens.accent.base} animating={!useContext(WorkingMarkPaused)} hidesWhenStopped={false} />;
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
